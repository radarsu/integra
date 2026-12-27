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

impl<'a> SourceMaps<'a> {
    /// `prepared`'s maps as a device with `features` takes them: block-compressed where it decodes
    /// them, else the plain ones (none: neither is whole).
    fn of(prepared: &'a Prepared, features: wgpu::Features) -> Option<SourceMaps<'a>> {
        match &prepared.compressed {
            Some(c) if SourceMaps::usable(c, features) => Some(SourceMaps::Compressed(Cow::Borrowed(c))),
            _ => prepared.surface.as_ref().filter(|t| textures::valid(t)).map(Cow::Borrowed).map(SourceMaps::Surface),
        }
    }

    fn usable(c: &CompressedSurface, features: wgpu::Features) -> bool {
        features.contains(c.format.feature()) && c.valid()
    }
}

/// A model's own surface maps on the GPU, and the finest of their levels it is drawn with
/// ([`Renderer::set_model_maps`], [`Renderer::fade_model_maps`]): a model's draws never sample a
/// level finer than `shown`, which moves towards `finest` at `rate` levels a second of
/// [`Frame::time`] as the model is drawn, so levels come and go without a step. Its whole levels
/// are kept by the views the draws bind, which start at level `base` (no GPU samples a level a
/// view leaves out); the rest, a fraction of a level, by the footprint the draws sample with
/// (`surface_footprint` in model.wgsl, anisotropic filtering included where the GPU keeps to the
/// footprint it is given: Mesa's software GL does not).
pub(crate) struct Surface {
    /// Base colour, normal and ORM, every level.
    pub(crate) views: [wgpu::TextureView; 3],
    /// Level 0's size, texels.
    pub(crate) size: [u32; 2],
    pub(crate) shown: f32,
    pub(crate) finest: f32,
    pub(crate) rate: f32,
    /// The level the views its draws bind start at.
    pub(crate) base: u32,
    /// [`Frame::time`] when it was last drawn (none: not yet).
    pub(crate) at: Option<f32>,
    /// The most pixels a metre of it covered on screen since [`Renderer::clear_pixels_per_metre`].
    pub(crate) seen: f32,
}

impl Surface {
    fn new(views: [wgpu::TextureView; 3]) -> Surface {
        let size = [views[0].texture().width(), views[0].texture().height()];
        Surface { views, size, shown: 0.0, finest: 0.0, rate: 0.0, base: 0, at: None, seen: 0.0 }
    }

    /// An instance of its model drawn at `time` ([`Frame::time`]), a metre of it covering
    /// `pixels` on screen: the level shown moves on towards the finest by the time since it was
    /// last drawn (a frame's worth at most, so a model not drawn for a while does not jump).
    /// Whether its draws' views should start at another level now ([`Renderer::rebind_surfaces`]).
    pub(crate) fn drawn(&mut self, time: f32, pixels: f32) -> bool {
        self.seen = self.seen.max(pixels);
        let dt = self.at.map_or(0.0, |at| (time - at).clamp(0.0, MAX_FADE_STEP_S));
        self.at = Some(time);
        let step = self.rate * dt;
        self.shown = if self.shown > self.finest {
            (self.shown - step).max(self.finest)
        } else {
            (self.shown + step).min(self.finest)
        };
        self.whole() != self.base
    }

    /// The level its draws' views start at for what they show: the whole levels of `shown`.
    fn whole(&self) -> u32 {
        (self.shown.max(0.0) as u32).min(self.views[0].texture().mip_level_count() - 1)
    }

    /// The finest level its draws sample, counted from the first their views bind
    /// (`draw.params.x` less one, model.wgsl `surface_finest`).
    pub(crate) fn finest_bound(&self) -> f32 {
        (self.shown - self.base as f32).max(0.0)
    }

    /// The views its draws bind starting at level `base`: every map from there on.
    fn bound(&self, base: u32) -> [wgpu::TextureView; 3] {
        let from = wgpu::TextureViewDescriptor { base_mip_level: base, ..Default::default() };
        self.views.each_ref().map(|view| view.texture().create_view(&from))
    }
}

/// The longest step of time a model's maps fade by between two frames it is drawn in (s): a
/// model unseen for a while picks up its fade where it left it.
const MAX_FADE_STEP_S: f32 = 0.1;

/// What a model's surface maps are on the GPU ([`Renderer::model_maps`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelMaps {
    /// Their level 0's size, texels.
    pub size: [u32; 2],
    /// The finest level its draws sample now (0: level 0; fractional while fading).
    pub shown: f32,
    /// The level that fades towards ([`Renderer::fade_model_maps`]).
    pub finest: f32,
    /// The most pixels a metre of it covered on screen since
    /// [`Renderer::clear_pixels_per_metre`] (0: not drawn since).
    pub pixels_per_metre: f32,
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
        let (strands, maps) = match prepared {
            Cow::Borrowed(p) => (p.strands.as_ref().map(Cow::Borrowed), SourceMaps::of(p, features)),
            Cow::Owned(p) => {
                let usable = |c: &CompressedSurface| SourceMaps::usable(c, features);
                let maps = match p.compressed {
                    Some(c) if usable(&c) => Some(SourceMaps::Compressed(Cow::Owned(c))),
                    _ => p.surface.filter(textures::valid).map(|t| SourceMaps::Surface(Cow::Owned(t))),
                };
                (p.strands.map(Cow::Owned), maps)
            }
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
        let maps = source.maps.as_ref().and_then(|maps| self.surface_views(maps));
        let textures = self.model_textures(own_atlas.as_ref(), maps.as_ref());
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
            atlas: own_atlas,
            surface: maps.map(Surface::new),
            materials: source.materials,
            decals: source.decals,
            center: source.center,
            radius: source.radius,
        }
    }

    /// `maps` on this renderer's device, their levels over the settings' texture size left out;
    /// none where the device does not decode their blocks (a new device that does not draws the
    /// model untextured).
    fn surface_views(&self, maps: &SourceMaps<'_>) -> Option<[wgpu::TextureView; 3]> {
        let (device, queue, most) = (&self.device, &self.queue, self.settings.texture_size);
        match maps {
            SourceMaps::Compressed(c) => {
                device.features().contains(c.format.feature()).then(|| upload_compressed(device, queue, c, most))
            }
            SourceMaps::Surface(t) => Some(
                self.mipmaps
                    .upload(device, queue, t, most)
                    .map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default())),
            ),
        }
    }

    /// What a model's draws bind of its own: its decal atlas (none: the shared transparent
    /// stand-in) and its surface maps (none: a white, flat stand-in).
    fn model_textures(
        &self,
        atlas: Option<&wgpu::TextureView>,
        maps: Option<&[wgpu::TextureView; 3]>,
    ) -> wgpu::BindGroup {
        let atlas = atlas.unwrap_or(&self.no_decals);
        let [base, normal, orm] = match maps {
            Some([b, n, o]) => [b, n, o],
            None => [&self.white, &self.flat_normal, &self.white],
        };
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("model textures"),
            layout: &self.layouts.model_textures,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(atlas) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.atlas_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(base) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(normal) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(orm) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.surface_sampler) },
            ],
        })
    }

    /// Put `maps` (`Prepared::surface` or `compressed`, as [`Renderer::upload_prepared`] takes
    /// them; their strands are not used) on the GPU in place of model `id`'s surface maps: a
    /// model's maps grown or shrunk as it is needed nearer or further (a character's look,
    /// another of its texture tiers). What the model showed it shows still: its draws keep
    /// sampling no level finer than the one they sampled ([`Renderer::model_maps`]'s `shown`,
    /// counted from the new maps' level 0), and the finer levels the new maps bring fade in
    /// at `fade` levels a second as it is drawn ([`Renderer::fade_model_maps`] says otherwise).
    /// So a model faded out to the level a smaller set of maps starts at
    /// ([`Renderer::fade_model_maps`]) takes them without a change on screen, and a larger set
    /// shows nothing new until it fades in. Nothing for a model released, untextured or maps
    /// that are not whole (or that the device does not decode).
    pub fn set_model_maps(&mut self, id: ModelId, maps: &Prepared, fade: f32) {
        let Some(Some(model)) = self.models.get(id.0) else { return };
        let Some(old) = &model.surface else { return };
        let Some(views) = SourceMaps::of(maps, self.device.features()).and_then(|m| self.surface_views(&m)) else {
            return;
        };
        let mut surface = Surface::new(views);
        let longest = |size: [u32; 2]| size[0].max(size[1]).max(1) as f32;
        let finer = (longest(surface.size) / longest(old.size)).log2();
        surface.shown = (old.shown + finer).max(0.0);
        (surface.finest, surface.rate, surface.at, surface.seen) = (0.0, fade, old.at, old.seen);
        surface.base = surface.whole();
        let textures = self.model_textures(model.atlas.as_ref(), Some(&surface.bound(surface.base)));
        let model = self.models[id.0].as_mut().expect("found above");
        for view in &model.surface.as_ref().expect("found above").views {
            view.texture().destroy();
        }
        model.surface = Some(surface);
        model.textures = textures;
    }

    /// Have model `id`'s draws fade towards sampling no level of its surface maps finer than
    /// `finest` (0: all of them), at `fade` levels a second as it is drawn: out before its maps
    /// give way to smaller ones ([`Renderer::set_model_maps`]), so their going is not seen.
    pub fn fade_model_maps(&mut self, id: ModelId, finest: f32, fade: f32) {
        if let Some(Some(GpuModel { surface: Some(surface), .. })) = self.models.get_mut(id.0) {
            (surface.finest, surface.rate) = (finest.max(0.0), fade);
        }
    }

    /// What model `id`'s surface maps are on the GPU, which of their levels its draws sample and
    /// how large it was last seen; none for a model released or untextured.
    pub fn model_maps(&self, id: ModelId) -> Option<ModelMaps> {
        let surface = self.models.get(id.0)?.as_ref()?.surface.as_ref()?;
        Some(ModelMaps {
            size: surface.size,
            shown: surface.shown,
            finest: surface.finest,
            pixels_per_metre: surface.seen,
        })
    }

    /// Bind each model's surface maps from the level its draws' views should start at, where that
    /// moved as it was drawn ([`Surface::drawn`]).
    pub(crate) fn rebind_surfaces(&mut self) {
        for index in 0..self.models.len() {
            let Some(Some(model)) = self.models.get(index) else { continue };
            let Some(surface) = model.surface.as_ref().filter(|s| s.whole() != s.base) else { continue };
            let base = surface.whole();
            let textures = self.model_textures(model.atlas.as_ref(), Some(&surface.bound(base)));
            let model = self.models[index].as_mut().expect("found above");
            model.textures = textures;
            model.surface.as_mut().expect("found above").base = base;
        }
    }

    /// Start counting anew how large each textured model is seen ([`ModelMaps::pixels_per_metre`]):
    /// a caller deciding which maps its models need asks, then clears, at its own pace.
    pub fn clear_pixels_per_metre(&mut self) {
        for surface in self.models.iter_mut().flatten().filter_map(|m| m.surface.as_mut()) {
            surface.seen = 0.0;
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

    /// A building's mesh of `vertices` and `indices` ([`Renderer::upload_built`]) whose vertices are
    /// still to be written, for one too large to go up in a frame: [`Renderer::write_built`] every
    /// one of them, as few a frame as the frame can spare, before the mesh is drawn.
    pub fn reserve_built(&mut self, vertices: &[BuiltVertex], indices: &[u32]) -> MeshId {
        self.meshes.reserve_built(&self.device, &self.queue, vertices, indices)
    }

    /// Write `vertices` over a building mesh's from `first` on: one reserved, or one drawn whose light
    /// or colour changed there. Each stands where it did when the mesh was made, and is shaded anew:
    /// a few faces darkened cost those faces, not the mesh. Nothing for a mesh removed.
    pub fn write_built(&mut self, mesh: MeshId, first: usize, vertices: &[BuiltVertex]) {
        self.meshes.write_built(&self.queue, mesh, first, vertices)
    }

    /// A plain mesh of `vertices` and `indices` ([`Renderer::upload_mesh`], [`Shading::Plain`]) whose
    /// vertices are still to be written, for one too large to go up in a frame: every one of them by
    /// [`Renderer::write_mesh`] before the mesh is drawn.
    pub fn reserve_mesh(&mut self, vertices: &[MeshVertex], indices: &[u32]) -> MeshId {
        self.meshes.reserve_plain(&self.device, &self.queue, vertices, indices)
    }

    /// Write `vertices` over a mesh's reserved by [`Renderer::reserve_mesh`] from `first` on, as
    /// [`Renderer::write_built`] writes a building's.
    pub fn write_mesh(&mut self, mesh: MeshId, first: usize, vertices: &[MeshVertex]) {
        self.meshes.write_plain(&self.queue, mesh, first, vertices)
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
        let unbuilt = drawn.iter().any(|part| !self.pipelines.impostor_bake.contains_key(&part.1));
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
            baked: &self.baked,
            burns: &self.burns.view,
            shelter: &self.shelter.view,
            air: self.air.as_ref(),
            weathering: &self.weathering_buffer,
            decals: self.decal_buffer.as_deref(),
            indirect: self.indirect.gpu.as_ref(),
            lights: self.local.gpu.as_ref(),
            water: self.water.as_ref(),
            temporal: None,
            screen: None,
            blur: None,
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

    /// The radius (metres, at scale 1) of the sphere each frame of impostor `mesh` spans
    /// ([`Renderer::bake_impostor`]): over [`IMPOSTOR_FRAME_TEXELS`] texels, how fine a picture it is.
    pub fn impostor_radius(&self, mesh: MeshId) -> f32 {
        self.meshes.radius(mesh)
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

    /// Take the blades rooted where `cut` says (`(x, z)`, world metres) out of a field: dug away, built
    /// on. The others stand exactly as they did, and nothing is uploaded that did not move.
    pub fn cut_blades(&mut self, blades: BladesId, cut: impl Fn(f32, f32) -> bool) {
        self.blades.cut(&self.queue, blades, cut);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A small baked model (a ball on two bones) wearing `maps` all over, repeating every metre
    /// across it.
    fn textured(renderer: &mut Renderer, maps: &Prepared) -> ModelId {
        let recipe = r##"{ "name": "pair", "resolution": 0.06,
            "bones": [ { "name": "hips", "at": [0, 0.8, 0] }, { "name": "chest", "parent": "hips", "at": [0, 1.3, 0] } ],
            "materials": { "skin": { "color": "#a08070", "roughness": 0.6 } },
            "parts": [ { "name": "low", "bone": "hips", "material": "skin",
                         "shape": { "sphere": { "c": [0, 0.8, 0], "r": 0.35 } } } ] }"##;
        let read = |p: &str| (p == "pair.json").then(|| recipe.to_string());
        let mut baked = integra_model::bake(&integra_model::load("pair.json", &read).expect("recipe")).expect("bakes");
        for v in &mut baked.vertices {
            v.material |= integra_model::bake::TEXTURED;
            v.uv = [v.position[0], v.position[1]];
        }
        renderer.upload_prepared(&baked, maps)
    }

    fn maps(size: u32) -> Prepared {
        let n = (size * size) as usize;
        let textures = integra_model::bake::Textures {
            width: size,
            height: size,
            base_color: [200, 150, 120, 255].repeat(n),
            normal: [128, 128, 255, 255].repeat(n),
            orm: [255, 150, 0, 0].repeat(n),
        };
        Prepared { surface: Some(textures), compressed: None, strands: None }
    }

    #[test]
    fn maps_swapped_for_finer_ones_show_what_they_showed_and_fade_the_rest_in() {
        let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(32, 32, settings)) else {
            eprintln!("skipped: no headless renderer");
            return;
        };
        let id = textured(&mut renderer, &maps(64));
        let held = |r: &Renderer| r.gpu_memory().part(GpuUse::Models).texture_bytes;
        let before = held(&renderer);
        let on = renderer.model_maps(id).expect("textured");
        assert_eq!((on.size, on.shown, on.finest), ([64, 64], 0.0, 0.0));
        renderer.set_model_maps(id, &maps(256), 4.0);
        let on = renderer.model_maps(id).expect("textured");
        assert_eq!((on.size, on.shown, on.finest), ([256, 256], 2.0, 0.0), "64 is the new maps' level 2");
        // Three maps with their chains: 256² and its levels where 64² and its were.
        let bytes = |s: u32| integra_model::tiers::rgba8_bytes(s, s);
        assert_eq!(held(&renderer), before - bytes(64) + bytes(256));
        // Drawn: the finer levels come at 4 a second, a frame's worth at a time.
        let surface = renderer.models[id.0].as_mut().unwrap().surface.as_mut().unwrap();
        for frame in 0..=30 {
            surface.drawn(frame as f32 / 60.0, 100.0);
        }
        assert!((surface.shown - 0.0).abs() < 1e-5, "two levels in half a second: {}", surface.shown);
        assert_eq!(surface.seen, 100.0);
        // Faded out to the coarser maps' top, then swapped for them: nothing changes on screen.
        renderer.fade_model_maps(id, 2.0, 4.0);
        let surface = renderer.models[id.0].as_mut().unwrap().surface.as_mut().unwrap();
        for frame in 31..=70 {
            surface.drawn(frame as f32 / 60.0, 100.0);
        }
        assert!((surface.shown - 2.0).abs() < 1e-5, "{}", surface.shown);
        renderer.set_model_maps(id, &maps(64), 4.0);
        let on = renderer.model_maps(id).expect("textured");
        assert_eq!((on.size, on.shown, on.finest), ([64, 64], 0.0, 0.0));
        assert_eq!(held(&renderer), before, "back to what it held");
        renderer.clear_pixels_per_metre();
        assert_eq!(renderer.model_maps(id).expect("textured").pixels_per_metre, 0.0);
    }

    #[test]
    fn a_model_unseen_for_a_while_takes_up_its_fade_where_it_left_it() {
        let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(32, 32, settings)) else {
            eprintln!("skipped: no headless renderer");
            return;
        };
        let id = textured(&mut renderer, &maps(64));
        renderer.set_model_maps(id, &maps(128), 2.0);
        let surface = renderer.models[id.0].as_mut().unwrap().surface.as_mut().unwrap();
        surface.drawn(0.0, 10.0);
        surface.drawn(5.0, 10.0);
        assert!((surface.shown - (1.0 - 2.0 * MAX_FADE_STEP_S)).abs() < 1e-5, "{}", surface.shown);
    }

    /// `size`² maps whose base colour is a black and white checker of `cell`² texels, flat
    /// otherwise.
    fn checker(size: u32, cell: u32) -> Prepared {
        let mut maps = maps(size);
        let textures = maps.surface.as_mut().expect("plain maps");
        for (i, texel) in textures.base_color.chunks_mut(4).enumerate() {
            let (x, y) = (i as u32 % size / cell, i as u32 / size / cell);
            texel.copy_from_slice(if (x + y) % 2 == 0 { &[255; 4] } else { &[0, 0, 0, 255] });
        }
        maps
    }

    /// A model's draws sample no level of its maps finer than `shown`: a checker whose texels
    /// cover a few pixels each shows its contrast with every level allowed, and none (its levels
    /// averaged to grey) with only its coarsest. On either backend (`INTEGRA_BACKEND=webgl`),
    /// anisotropic filtering on: whole levels are left out of the views drawn, which holds on
    /// Mesa's software GL too, whose anisotropic filtering does not keep to the footprint
    /// `surface_footprint` gives it (it holds fractions of a level on WebGPU's lavapipe).
    #[test]
    fn a_model_s_draws_sample_no_level_finer_than_the_one_shown() {
        const SIZE: u32 = 64;
        let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(SIZE, SIZE, settings)) else {
            eprintln!("skipped: no headless renderer");
            return;
        };
        let id = textured(&mut renderer, &checker(16, 4));
        let models = [ModelInstance {
            model: id,
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            bones: Shared::EMPTY,
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash: ModelInstance::NO_FLASH,
            dissolve: ModelInstance::SOLID,
        }];
        // The ball (0.7 m across) fills half the picture: a texel (1/16 m) about two pixels.
        let camera =
            Camera { eye: [0.0, 1.6, 1.2], target: [0.0, 1.6, 0.0], fov_y: 1.0, near: 0.1, far: 50.0, up: Camera::UP };
        let mut contrast = |finest: f32| {
            let surface = renderer.models[id.0].as_mut().unwrap().surface.as_mut().unwrap();
            (surface.shown, surface.finest) = (finest, finest);
            let frame = Frame {
                vfx: Vfx::NONE,
                camera,
                meshes: &[],
                blades: Blades::NONE,
                boxes: &[],
                box_sets: &[],
                spheres: &[],
                models: &models,
                particles: &[],
                guides: Guides::NONE,
                effects: Effects::NONE,
                lighting: Lighting::studio(),
                clearing: Clearing::NONE,
                tags: Tags::NONE,
                outlines: false,
                ui: None,
                time: 0.0,
                wind: [0.0; 2],
                speed: Speed::NONE,
                engulf: Engulf::NONE,
                slow: Slow::NONE,
                impacts: [ImpactPulse::NONE; 2],
                edge: EdgePulse::NONE,
                weather: Weather::NONE,
                lens: Lens::PLAY,
                handover: Handover::NONE,
            };
            let picture = renderer.render_image(&frame).expect("a frame");
            // The luminance's spread over the middle of the picture, all of it ball.
            let middle = SIZE * 3 / 8..SIZE * 5 / 8;
            let middle = middle.clone().flat_map(|y| middle.clone().map(move |x| (x, y)));
            let luma: Vec<f32> = middle
                .map(|(x, y)| ((y * SIZE + x) * 4) as usize)
                .map(|at| picture[at..at + 3].iter().map(|&c| f32::from(c)).sum::<f32>() / 3.0)
                .collect();
            let mean = luma.iter().sum::<f32>() / luma.len() as f32;
            (luma.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / luma.len() as f32).sqrt()
        };
        // A cell is four texels at level 0, one at level 2; level 3 on is grey.
        let [all, one, half, two, coarsest] = [0.0, 1.0, 1.5, 2.0, 4.0].map(&mut contrast);
        println!(
            "the checker's contrast: {all:.1} with every level, {one:.1} from level 1, {half:.1} from 1.5, {two:.1} from 2, {coarsest:.1} at the coarsest"
        );
        assert!(all > 15.0, "seen close, the checker shows: {all}");
        assert!(coarsest < all / 3.0, "its coarsest level is grey, but for the shading: {coarsest} against {all}");
        assert!(two < all * 0.75 && two > coarsest, "from level 2: {two} ({coarsest} to {all})");
        // A fraction of a level is kept by the footprint alone, which Mesa's GL does not keep to.
        if std::env::var("INTEGRA_BACKEND").as_deref() != Ok("webgl") {
            assert!(two + 0.5 < half && half + 0.5 < one, "from level 1.5: {half} ({two} to {one})");
        }
    }
}
