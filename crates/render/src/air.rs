//! The atmosphere on `High` (`atmosphere.rs` is the model): its lookup tables and the volumetric
//! light, computed on the GPU (air_luts.wgsl) and read by every scene shader (air_high.wgsl).
//!
//! | Table | Size | Redone when | Work |
//! |---|---|---|---|
//! | transmittance | [`TRANSMITTANCE`] | the medium changes (atmosphere, haze) | one thread a texel, `TRANSMITTANCE_STEPS` samples |
//! | multiple scattering | [`MULTIPLE`] | the medium changes | one thread a texel, `MULTIPLE_RAYS` × `MULTIPLE_STEPS` samples |
//! | sky view | [`SKY_VIEW`] | the medium, the sun or moon, or the eye's height (by [`EYE_STEP`]) changes | one thread a texel, `SKY_STEPS` samples, two bodies |
//! | aerial perspective | [`AERIAL`] | every frame (it follows the camera) | one thread a column, `AERIAL_STEPS` samples a slice, two bodies |
//! | the sky's environment map | [`TRANSMITTANCE`], [`environment::LEVELS`](crate::environment::LEVELS) layers | every frame, a layer (`environment.rs`) | one thread a texel |
//! | volume | [`Volumetrics`]'s grid | every frame, when on | one thread a column, a sample a slice: one shadow tap, the local lights, the fog it passes through |
//!
//! The volume reaches as far as the shadows do ([`Lighting::shadow_distance`](crate::Lighting)),
//! [`VOLUME_REACH`] at most (its slices stay fine near the eye however far the shadows reach);
//! past it the mist is analytic, lit alike, and the ground haze is the aerial perspective's.
//! Every table is `rgba16float`. All of it runs between the shadow maps and the scene.
//!
//! **Fog from effects** ([`FogBlob`](crate::FogBlob), `Vfx::fog`): balls of smoke, dust or
//! glowing mist added to the volume's medium where they are, so a boss's smoke screen fills the
//! air, takes the sun's shafts and the lamps' halos, glows with its own light and hides what is
//! behind it, as the mist does. Each frame those within the volume's reach that the view can see
//! are kept, the nearest first, at most [`MAX_FOG`]; each column of the volume first picks those
//! its ray passes through (at most `COLUMN_FOG` in the shader), so a fog costs only the columns
//! it is in. None: nothing more than a count of nothing read once a column. Without the volume
//! (volumetrics off, no sun shadows, `Fallback`) fog is not drawn.

use integra_math::ease::smoothstep;

use crate::atmosphere::{self, Model};
use crate::environment::{self, Environment, Refresh};
use crate::lighting::Lighting;
use crate::math::Vec3;
use crate::uploads;

/// (The sky's environment map shares its array, `environment.rs`, and so its size.)
pub(crate) const TRANSMITTANCE: (u32, u32) = (256, 128);
pub(crate) const MULTIPLE: (u32, u32) = (32, 32);
pub(crate) const SKY_VIEW: (u32, u32) = (256, 128);
pub(crate) const AERIAL: [u32; 3] = [32, 32, 32];
/// The sky view is redone when the eye's height moves by this much, metres.
const EYE_STEP: f32 = 5.0;
/// The furthest the volume reaches, metres: light shafts are near things.
pub(crate) const VOLUME_REACH: f32 = 80.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const GROUP: u32 = 8;

/// The most fog blobs ([`FogBlob`](crate::FogBlob)) the volume takes a frame, the nearest kept.
pub const MAX_FOG: usize = 32;

/// The fog the volume takes this frame, as air_luts.wgsl's `AirFog` reads it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FogUniform {
    /// x: how many.
    count: [u32; 4],
    blobs: [crate::FogBlob; MAX_FOG],
}

/// How much volumetric light (light shafts in mist and haze) is drawn, on `High` only: none
/// (the mist stays analytic), or a froxel grid over the near frustum at half or full rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum Volumetrics {
    Off,
    /// A froxel every [`HALF_TILE`] pixels across, [`HALF_SLICES`] deep.
    Half,
    /// A froxel every [`FULL_TILE`] pixels across, [`FULL_SLICES`] deep.
    Full,
}

pub const HALF_TILE: u32 = 16;
pub const HALF_SLICES: u32 = 32;
pub const FULL_TILE: u32 = 8;
pub const FULL_SLICES: u32 = 64;

impl Volumetrics {
    /// The froxel grid for a `width × height` target; `None` when off.
    pub fn grid(self, width: u32, height: u32) -> Option<[u32; 3]> {
        let (tile, slices) = match self {
            Volumetrics::Off => return None,
            Volumetrics::Half => (HALF_TILE, HALF_SLICES),
            Volumetrics::Full => (FULL_TILE, FULL_SLICES),
        };
        Some([width.div_ceil(tile).max(1), height.div_ceil(tile).max(1), slices])
    }
}

/// The atmosphere's part of the scene uniform, laid out as `air` through `night` in
/// common.wgsl's `Scene`, and after it the storm's deck under the sky's clouds (`storm`:
/// storm.rs), which the sky is drawn with on every tier, with an atmosphere or without.
pub(crate) type AirUniform = [[f32; 4]; ATMOSPHERE + crate::storm::VEC4S];

/// The atmosphere's own lanes.
const ATMOSPHERE: usize = 13;

/// The scene uniform's atmosphere for `lighting` seen from height `eye_y`: `drawn` when the
/// tables are (`High`), with the volume reaching `volume` metres (0: none) and the aerial
/// perspective `reach`. The stars are set on every tier.
pub(crate) fn uniform(lighting: &Lighting, eye_y: f32, drawn: bool, volume: f32, reach: f32) -> AirUniform {
    let mut u = [[0.0; 4]; ATMOSPHERE + crate::storm::VEC4S];
    u[ATMOSPHERE..].copy_from_slice(&crate::storm::uniform(&lighting.sky.clouds.storm));
    let Some(air) = &lighting.sky.air else { return u };
    let m = atmosphere::model(air, lighting.fog.haze);
    let medium = &m.medium;
    let (zenith, horizon) = atmosphere::sky_scale(&lighting.sky, &m);
    let [(sun, solar), (moon, lunar)] = m.bodies();
    // Stars once the sun is well down, fewer the more cloud.
    let stars = smoothstep(-4.0, -14.0, air.time.sun.elevation) * (1.0 - lighting.sky.clouds.coverage.clamp(0.0, 1.0));
    // The weather darkening the sky dims what lights the clouds and the discs alike.
    let dim = luminance(horizon).clamp(0.0, 1.0);
    let v4 = |v: Vec3, w: f32| [v[0], v[1], v[2], w];
    // Pass exact continuous ground haze into the shader (`scene.ozone.w`) so aerial perspective
    // and volumetric fog transition smoothly every frame even while sky LUTs update on coarser steps.
    let haze = if lighting.fog.haze.is_finite() { lighting.fog.haze.max(0.0) * 1000.0 } else { 0.0 };
    u[0] = [if drawn { 1.0 } else { 0.0 }, volume, volume, reach];
    u[1] = v4(medium.rayleigh, medium.g);
    u[2] = v4(medium.mie_scatter, medium.mie_extinction);
    u[3] = v4(medium.ozone, haze);
    u[4] = v4(medium.albedo, stars);
    u[5] = v4(medium.ground, (eye_y * 0.001).max(0.001));
    u[6] = v4(sun, if lighting.sky.sun_disc { 1.0 } else { 0.0 });
    u[7] = v4(solar, dim);
    u[8] = v4(moon, 0.0);
    u[9] = v4(lunar, 0.0);
    u[10] = v4(zenith, 0.0);
    u[11] = v4(horizon, 0.0);
    u[12] = v4(atmosphere::NIGHT_GLOW, 0.0);
    u
}

fn luminance(c: Vec3) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// What has to be redone this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AirPlan {
    pub(crate) tables: bool,
    pub(crate) sky: bool,
    pub(crate) aerial: bool,
    pub(crate) volume: bool,
    /// What of the sky's environment map is redone (none: it is off).
    pub(crate) environment: Option<Refresh>,
}

/// What a sky view was made for.
#[derive(Clone, Copy, PartialEq)]
struct SkyKey {
    medium: atmosphere::Medium,
    bodies: [(Vec3, Vec3); 2],
    eye: i32,
}

/// A table's view (which keeps its texture).
struct Table {
    view: wgpu::TextureView,
}

fn table(device: &wgpu::Device, label: &str, size: [u32; 3], dimension: wgpu::TextureDimension) -> Table {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] },
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format: FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    Table { view: texture.create_view(&wgpu::TextureViewDescriptor::default()) }
}

/// The tables' compute pipelines, compiled lazily on first actual atmosphere draw (`OnceCell`).
struct AirPipelines {
    transmittance: wgpu::ComputePipeline,
    multiple: wgpu::ComputePipeline,
    sky_view: wgpu::ComputePipeline,
    aerial: wgpu::ComputePipeline,
    volume: wgpu::ComputePipeline,
}

/// The tables, their passes and what they were last made for.
pub(crate) struct AirTables {
    device: wgpu::Device,
    pipeline_cache: Option<wgpu::PipelineCache>,
    sampler: wgpu::Sampler,
    /// The transmittance table, and in the layers after it the sky's environment map while there is
    /// one: what the scene binds, and the table alone.
    maps: wgpu::TextureView,
    transmittance: Table,
    environment: Option<Environment>,
    multiple: Table,
    sky_view: Table,
    pub(crate) panorama: Option<crate::panorama::Panorama>,
    aerial: Table,
    scene_layout: wgpu::BindGroupLayout,
    first_layout: wgpu::BindGroupLayout,
    plain_layout: wgpu::BindGroupLayout,
    volume_layout: wgpu::BindGroupLayout,
    pipelines: std::cell::OnceCell<AirPipelines>,
    transmittance_group: wgpu::BindGroup,
    multiple_group: wgpu::BindGroup,
    sky_view_group: wgpu::BindGroup,
    aerial_group: wgpu::BindGroup,
    medium: Option<atmosphere::Medium>,
    sky: Option<SkyKey>,
    /// Frames remaining before a haze-only change may rebuild the GPU transmittance/multiple LUTs
    /// again, keeping smooth weather transitions from saturating the GPU with LUT rebuilds.
    haze_cooldown: u8,
    /// The fog the volume takes this frame (`FogUniform`), and what was last written to it.
    fog: wgpu::Buffer,
    fog_kept: Box<FogUniform>,
    fog_order: Vec<(f32, u32)>,
}

/// What of the atmosphere is sized to the output: the volume, and the bind groups reading the
/// frame's view, scene and shadows.
pub(crate) struct FrameAir {
    scene_group: wgpu::BindGroup,
    /// What the environment map's capture reads the sky from, while there is one.
    sky_group: Option<wgpu::BindGroup>,
    volume: Option<(Table, wgpu::BindGroup, [u32; 3])>,
    /// A 1×1×1 stand-in the scene reads when there is no volume.
    empty: Option<Table>,
}

pub(crate) fn storage(binding: u32, dimension: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: FORMAT,
            view_dimension: dimension,
        },
        count: None,
    }
}

pub(crate) fn sampled(
    binding: u32,
    dimension: wgpu::TextureViewDimension,
    stages: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: dimension,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) fn sampler_at(binding: u32, stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

pub(crate) fn uniform_at(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// The scene shaders' entries for the atmosphere in the view-and-lighting layout (`High`).
pub(crate) fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 5] {
    let stages = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
    [
        sampler_at(9, stages),
        sampled(10, wgpu::TextureViewDimension::D2Array, stages),
        sampled(11, wgpu::TextureViewDimension::D2, stages),
        sampled(12, wgpu::TextureViewDimension::D3, stages),
        sampled(13, wgpu::TextureViewDimension::D3, stages),
    ]
}

pub(crate) fn entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
}

impl AirTables {
    /// The tables, with the sky's environment map if `reflected` ([`Settings::environment`](crate::Settings)).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline_cache: Option<wgpu::PipelineCache>,
        reflected: bool,
    ) -> AirTables {
        let d2 = wgpu::TextureDimension::D2;
        let layers = if reflected { environment::LEVELS } else { 0 };
        let maps = table(device, "air transmittance", [TRANSMITTANCE.0, TRANSMITTANCE.1, 1 + layers], d2);
        let texture = maps.view.texture();
        let layer = |layer: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("air transmittance"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        let transmittance = Table { view: layer(0) };
        let layers: Vec<_> = (0..layers).map(|k| layer(1 + k)).collect();
        let maps = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let multiple = table(device, "air multiple scattering", [MULTIPLE.0, MULTIPLE.1, 1], d2);
        let sky_view = table(device, "air sky view", [SKY_VIEW.0, SKY_VIEW.1, 1], d2);
        let aerial = table(device, "air aerial perspective", AERIAL, wgpu::TextureDimension::D3);
        // Azimuth wraps (the sky view's x); every other axis is clamped by its reader.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("air"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let environment = reflected.then(|| {
            Environment::new(device, queue, pipeline_cache.clone(), &layers, TRANSMITTANCE, &sampler)
        });
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let compute = wgpu::ShaderStages::COMPUTE;
        let scene_layout = layout(
            "air scene",
            &[
                uniform_at(0),
                uniform_at(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: compute,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ]
            .into_iter()
            // The local lights (lights_high.wgsl): the volume's lamps and their hero shadows.
            .chain(crate::lights::layout_entries(compute))
            .collect::<Vec<_>>(),
        );
        let first_layout = layout("air transmittance", &[storage(3, wgpu::TextureViewDimension::D2)]);
        let reads = |out: wgpu::BindGroupLayoutEntry| {
            [
                sampler_at(0, compute),
                sampled(1, wgpu::TextureViewDimension::D2, compute),
                sampled(2, wgpu::TextureViewDimension::D2, compute),
                out,
            ]
        };
        let plain_layout = layout("air tables", &reads(storage(3, wgpu::TextureViewDimension::D2)));
        // The frustum's tables also read the fog effects bring (the volume does).
        let frustum = [reads(storage(4, wgpu::TextureViewDimension::D3)).to_vec(), vec![uniform_at(5)]].concat();
        let volume_layout = layout("air frustum", &frustum);
        let fog = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("air fog"),
            size: size_of::<FogUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = |layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("air"), layout, entries })
        };
        let with = |second: &wgpu::TextureView, out: wgpu::BindGroupEntry<'_>, layout: &wgpu::BindGroupLayout| {
            group(
                layout,
                &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(&sampler) },
                    entry(1, &transmittance.view),
                    entry(2, second),
                    out,
                ],
            )
        };
        let transmittance_group = group(&first_layout, &[entry(3, &transmittance.view)]);
        let multiple_group = with(&sky_view.view, entry(3, &multiple.view), &plain_layout);
        let sky_view_group = with(&multiple.view, entry(3, &sky_view.view), &plain_layout);
        let aerial_group = group(
            &volume_layout,
            &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(&sampler) },
                entry(1, &transmittance.view),
                entry(2, &multiple.view),
                entry(4, &aerial.view),
                wgpu::BindGroupEntry { binding: 5, resource: fog.as_entire_binding() },
            ],
        );
        AirTables {
            device: device.clone(),
            pipeline_cache,
            sampler,
            maps,
            transmittance,
            environment,
            multiple,
            sky_view,
            panorama: None,
            aerial,
            scene_layout,
            first_layout,
            plain_layout,
            volume_layout,
            pipelines: std::cell::OnceCell::new(),
            transmittance_group,
            multiple_group,
            sky_view_group,
            aerial_group,
            medium: None,
            sky: None,
            haze_cooldown: 0,
            fog,
            fog_kept: Box::new(bytemuck::Zeroable::zeroed()),
            fog_order: Vec::new(),
        }
    }

    pub(crate) fn prewarm(&self) {
        self.pipelines();
        if let Some(environment) = &self.environment {
            environment.prewarm();
        }
    }

    /// The environment map's layers the scene reads (0: none).
    pub(crate) fn environment_levels(&self) -> u32 {
        if self.environment.is_some() { environment::LEVELS } else { 0 }
    }

    fn pipelines(&self) -> &AirPipelines {
        self.pipelines.get_or_init(|| {
            let module = crate::tier::shader_module(&self.device, crate::Tier::High, "air", crate::tier::Variant::FULL);
            let pipeline = |entry: &str, second: &wgpu::BindGroupLayout| {
                let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: &[Some(&self.scene_layout), Some(second)],
                    immediate_size: 0,
                });
                self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: self.pipeline_cache.as_ref(),
                })
            };
            AirPipelines {
                transmittance: pipeline("air_transmittance_lut", &self.first_layout),
                multiple: pipeline("air_multiple_lut", &self.plain_layout),
                sky_view: pipeline("air_sky_view_lut", &self.plain_layout),
                aerial: pipeline("air_aerial_lut", &self.volume_layout),
                volume: pipeline("air_volume", &self.volume_layout),
            }
        })
    }

    /// The fog the volume takes this frame: of `fog`, those within `reach` metres of `eye` that
    /// `visible` (a ball's centre and radius in view), the nearest first, at most [`MAX_FOG`].
    /// Written only when it changed.
    pub(crate) fn upload_fog(
        &mut self,
        queue: &wgpu::Queue,
        fog: &[crate::FogBlob],
        eye: [f32; 3],
        reach: f32,
        visible: impl Fn([f32; 3], f32) -> bool,
    ) {
        self.fog_order.clear();
        for (i, b) in fog.iter().enumerate() {
            let to = [b.centre[0] - eye[0], b.centre[1] - eye[1], b.centre[2] - eye[2]];
            let near = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt() - b.radius;
            if b.drawable() && near < reach && visible(b.centre, b.radius) {
                // Negated: the nearest first, as the descending sort orders the negations.
                self.fog_order.push((-near, i as u32));
            }
        }
        crate::sort::stable_descending(&mut self.fog_order, &mut Vec::new());
        let mut kept = FogUniform { count: [0; 4], blobs: [bytemuck::Zeroable::zeroed(); MAX_FOG] };
        for (slot, &(_, i)) in kept.blobs.iter_mut().zip(&self.fog_order) {
            *slot = fog[i as usize];
            kept.count[0] += 1;
        }
        if bytemuck::bytes_of(&kept) != bytemuck::bytes_of(&*self.fog_kept) {
            let used = 16 + size_of::<crate::FogBlob>() * (kept.count[0].max(self.fog_kept.count[0]) as usize);
            uploads::write_buffer(queue, &self.fog, 0, &bytemuck::bytes_of(&kept)[..used]);
            *self.fog_kept = kept;
        }
    }

    /// The bind groups and the volume for an output of `size` with `volumetrics`.
    pub(crate) fn frame(
        &self,
        device: &wgpu::Device,
        view: wgpu::BindGroupEntry<'_>,
        scene: &wgpu::Buffer,
        (shadow, shadow_sampler): (&wgpu::TextureView, &wgpu::Sampler),
        lights: &crate::lights::Gpu,
        grid: Option<[u32; 3]>,
    ) -> FrameAir {
        let sky_group = self.sky_group(view.clone(), scene);
        let scene_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("air scene"),
            layout: &self.scene_layout,
            entries: &[
                view,
                wgpu::BindGroupEntry { binding: 1, resource: scene.as_entire_binding() },
                entry(2, shadow),
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(shadow_sampler) },
            ]
            .into_iter()
            .chain(lights.entries())
            .collect::<Vec<_>>(),
        });
        let volume = grid.map(|size| {
            let volume = table(device, "air volume", size, wgpu::TextureDimension::D3);
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("air volume"),
                layout: &self.volume_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    entry(1, &self.transmittance.view),
                    entry(2, &self.multiple.view),
                    entry(4, &volume.view),
                    wgpu::BindGroupEntry { binding: 5, resource: self.fog.as_entire_binding() },
                ],
            });
            (volume, group, size)
        });
        let empty = volume.is_none().then(|| table(device, "air no volume", [1, 1, 1], wgpu::TextureDimension::D3));
        FrameAir { scene_group, sky_group, volume, empty }
    }

    /// What the environment map's capture reads the sky from (none: there is no map).
    fn sky_group(&self, view: wgpu::BindGroupEntry<'_>, scene: &wgpu::Buffer) -> Option<wgpu::BindGroup> {
        let environment = self.environment.as_ref()?;
        // The table's layer alone, of the array the capture writes another of.
        let transmittance = self.transmittance.view.texture().create_view(&wgpu::TextureViewDescriptor {
            label: Some("air transmittance"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            array_layer_count: Some(1),
            ..Default::default()
        });
        Some(environment.sky_group(view, scene, &self.sampler, &transmittance, self.sky()))
    }

    /// `frame` with the sky as it is now: a panorama was set or taken away.
    pub(crate) fn rebind_sky(&self, frame: &mut FrameAir, view: wgpu::BindGroupEntry<'_>, scene: &wgpu::Buffer) {
        frame.sky_group = self.sky_group(view, scene);
    }

    /// What the scene reads the sky from: the sky view, or the panorama in its place.
    fn sky(&self) -> &wgpu::TextureView {
        self.panorama.as_ref().map_or(&self.sky_view.view, |p| &p.view)
    }

    /// The scene shaders' bindings of the atmosphere (`layout_entries`).
    pub(crate) fn entries<'a>(&'a self, frame: &'a FrameAir) -> [wgpu::BindGroupEntry<'a>; 5] {
        let volume = match (&frame.volume, &frame.empty) {
            (Some((v, _, _)), _) => &v.view,
            (None, Some(e)) => &e.view,
            (None, None) => unreachable!("a frame has a volume or its stand-in"),
        };
        [
            wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            entry(10, &self.maps),
            entry(11, self.sky()),
            entry(12, &self.aerial.view),
            entry(13, volume),
        ]
    }
}

/// Fewest frames between two haze-only rebuilds of the GPU's tables on live frames (~130 ms at 60 Hz).
const HAZE_LUT_COOLDOWN: u8 = 8;

/// Whether `a` and `b` share every atmospheric property except ground haze.
fn same_except_haze(a: &atmosphere::Medium, b: &atmosphere::Medium) -> bool {
    atmosphere::Medium { haze: b.haze, ..*a } == *b
}

impl AirTables {
    /// The next frame's environment map is made afresh ([`Environment::forget`](environment::Environment::forget)).
    pub(crate) fn forget(&mut self) {
        if let Some(environment) = &mut self.environment {
            environment.forget();
        }
    }

    /// What to redo for `lighting` seen from `eye`; remembers it as done. A `still` redoes all it
    /// reads. A live frame whose ground haze alone changed (a weather coming or going) rebuilds the
    /// tables at most every [`HAZE_LUT_COOLDOWN`] frames: the aerial perspective takes the exact
    /// haze from the scene's uniform each frame.
    pub(crate) fn plan(
        &mut self,
        lighting: &Lighting,
        eye: [f32; 3],
        volume: bool,
        still: bool,
        mapped: bool,
    ) -> AirPlan {
        let panorama = self.panorama.is_some();
        let environment = self.environment.as_mut().filter(|_| mapped).map(|e| e.plan(lighting, eye, panorama, still));
        let alone = AirPlan { environment, ..AirPlan::default() };
        let Some(air) = lighting.sky.air.as_ref().filter(|_| !panorama) else { return alone };
        self.haze_cooldown = self.haze_cooldown.saturating_sub(1);
        let m: std::sync::Arc<Model> = atmosphere::model(air, lighting.fog.haze);
        let changed = self.medium != Some(m.medium);
        let hazier = !still && self.medium.as_ref().is_some_and(|kept| same_except_haze(kept, &m.medium));
        let tables = changed && !(hazier && self.haze_cooldown > 0);
        if tables {
            self.medium = Some(m.medium);
            self.haze_cooldown = HAZE_LUT_COOLDOWN;
        }
        let medium = self.medium.unwrap_or(m.medium);
        let key = SkyKey { medium, bodies: m.bodies(), eye: (eye[1] / EYE_STEP).round() as i32 };
        let sky = tables || self.sky != Some(key);
        self.sky = Some(key);
        AirPlan { tables, sky, aerial: true, volume, environment }
    }

    /// Compute what `plan` asks for, before the scene reads it.
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &AirPlan,
        frame: &FrameAir,
        profiler: &crate::timing::Profiler,
    ) {
        self.encode_tables(encoder, plan, frame, profiler);
        // After the sky it captures.
        if let (Some(refresh), Some(environment), Some(sky)) = (plan.environment, &self.environment, &frame.sky_group) {
            environment.encode(encoder, profiler, refresh, sky);
        }
    }

    fn encode_tables(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &AirPlan,
        frame: &FrameAir,
        profiler: &crate::timing::Profiler,
    ) {
        if !(plan.tables || plan.sky || plan.aerial || plan.volume) {
            return;
        }
        let pipes = self.pipelines();
        let stamp = profiler.pass("air");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("air"),
            timestamp_writes: stamp.as_ref().map(crate::timing::Stamp::compute),
        });
        pass.set_bind_group(0, &frame.scene_group, &[]);
        let mut run = |pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, size: [u32; 2]| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(1, group, &[]);
            pass.dispatch_workgroups(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        };
        if plan.tables {
            run(&pipes.transmittance, &self.transmittance_group, [TRANSMITTANCE.0, TRANSMITTANCE.1]);
            run(&pipes.multiple, &self.multiple_group, [MULTIPLE.0, MULTIPLE.1]);
        }
        if plan.sky {
            run(&pipes.sky_view, &self.sky_view_group, [SKY_VIEW.0, SKY_VIEW.1]);
        }
        if plan.aerial {
            run(&pipes.aerial, &self.aerial_group, [AERIAL[0], AERIAL[1]]);
        }
        if let (true, Some((_, group, size))) = (plan.volume, &frame.volume) {
            run(&pipes.volume, group, [size[0], size[1]]);
        }
    }
}

impl FrameAir {
    pub(crate) fn has_volume(&self) -> bool {
        self.volume.is_some()
    }
}

impl AirTables {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        if let Some(environment) = &self.environment {
            environment.walk(walk);
        }
        for table in [&self.transmittance, &self.multiple, &self.sky_view, &self.aerial] {
            walk.view(crate::GpuUse::Tables, &table.view);
        }
        if let Some(panorama) = &self.panorama {
            walk.view(crate::GpuUse::Tables, &panorama.view);
        }
        walk.buffer(crate::GpuUse::Frame, &self.fog);
    }
}

impl FrameAir {
    /// Free its volume (or stand-in) now (gpu.rs, *What is let go is destroyed*).
    pub(crate) fn destroy(&self) {
        for table in self.volume.iter().map(|(t, _, _)| t).chain(&self.empty) {
            table.view.texture().destroy();
        }
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for table in self.volume.iter().map(|(t, _, _)| t).chain(&self.empty) {
            walk.view(crate::GpuUse::Targets, &table.view);
        }
    }
}
