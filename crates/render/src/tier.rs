//! The renderer's tier: which GPU feature level a frame is drawn at, decided once per adapter.
//!
//! A tier is a promise about what the device offers, so code written for it never has to ask
//! again: everything at [`Tier::High`] may use compute passes, storage buffers and textures,
//! indirect draws and WebGPU's default limits, without a check of its own. It is decided from
//! what the adapter reports it can do, never from the backend's name: browser WebGPU and every
//! native backend that meets WebGPU's baseline (Vulkan, Metal, DX12) land on `High`; WebGL2,
//! and native OpenGL (wgpu's GL backend never reaches the baseline), on `Fallback`.
//!
//! How tiers diverge:
//!
//! - **Passes and pipelines** branch on the [`Tier`] the renderer holds (`Capabilities::tier`):
//!   a `High` technique (GPU culling, compute skinning, a better ambient occlusion) is built and
//!   encoded only there, and `Fallback` keeps the render-pass-only path it has today.
//! - **Shaders** are assembled by [`shader_module`] (from the files [`MODULES`] lists), which puts the tier's constants first
//!   (`TIER`, `TIER_FALLBACK`, `TIER_HIGH`), so WGSL can branch on `TIER` where the difference is
//!   a few lines. Directives a source starts with (`enable f16;`, `requires …;`, `diagnostic(…);`)
//!   are lifted above the constants, where WGSL wants them. What only a higher tier may even declare (a `var<storage>`, a storage texture)
//!   goes in a WGSL file of its own that only that tier's modules include: WebGL2 refuses the
//!   declaration even when nothing uses it. Every module with common.wgsl includes the tier's
//!   indirect light (indirect.wgsl at `High`, a stand-in without bindings at `Fallback`) and
//!   its local lights (lights_high.wgsl's clusters at `High`, lights_fallback.wgsl's uniform
//!   loop at `Fallback`).
//! - **Variants.** Within a tier a module is assembled for a [`Variant`] (the Flat path, the
//!   clouds, the sun's shadow maps, ambient occlusion, the shelter map, the lens, the effects'
//!   detail): each source says which variants include it, so a feature off leaves its file out or
//!   takes its stand-in. Then [`assemble`] keeps only the module-scope declarations its entry
//!   points reach, without comments or blank lines: what a variant cannot run is not in the
//!   program, though naga keeps code a false constant switches off. A module is cached by the
//!   variant reduced to what its own sources ask about, so a change of the clouds recompiles
//!   no post module.
//! - **The same bytes.** A module's WGSL is the same bytes for the same tier and variant on every
//!   build (no hash order in it), so a browser's shader cache can hold it.
//!
//! Planned, and not here until something needs it: **`Ultra`**, the native client's tier
//! (hardware ray tracing, mesh shaders, bindless resources, as far as wgpu offers them as native
//! features), above `High` and compiled only for native targets (`cfg(not(target_arch =
//! "wasm32"))`), so the browser build never carries it.

/// The feature level the renderer draws at; see the module documentation.
///
/// Ordered: a higher tier has everything a lower one has, so `tier >= Tier::High` reads as "at
/// least High".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// WebGL2's feature level: render passes only (no compute), uniform buffers only (no storage
    /// buffers or textures), WebGL2's limits. Kept so that browsers without WebGPU still play;
    /// it is kept working, not extended.
    Fallback,
    /// WebGPU's baseline: compute, storage buffers and textures, indirect draws, at least
    /// WebGPU's default limits. Browser WebGPU, and every native backend that meets it. New
    /// rendering work is written for this tier first.
    High,
}

/// What `High` needs of an adapter: WebGPU's own baseline, less what wgpu also counts there but
/// no `High` code relies on (presenting through other view formats, non-blocking query
/// resolves, f16 inside f32 shaders, Metal Shading Language 2.1, external texture copies,
/// texture compression, anisotropic filtering, and index values past 2^24 - 1: Dozen, the Vulkan
/// driver over Direct3D 12 that headless renders use on WSL's GPU, caps them there, and no draw
/// comes near it, a merged set holding at most `MAX_MERGED_BYTES` of vertices, under 3 million).
/// A tier's promise is what code may use, so a GPU is not dropped to `Fallback` for a gap that
/// nothing written for `High` would notice.
const HIGH: wgpu::DownlevelFlags = wgpu::DownlevelFlags::COMPUTE_SHADERS
    .union(wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE)
    .union(wgpu::DownlevelFlags::FRAGMENT_STORAGE)
    .union(wgpu::DownlevelFlags::VERTEX_STORAGE)
    .union(wgpu::DownlevelFlags::INDIRECT_EXECUTION)
    .union(wgpu::DownlevelFlags::BASE_VERTEX)
    .union(wgpu::DownlevelFlags::READ_ONLY_DEPTH_STENCIL)
    .union(wgpu::DownlevelFlags::NON_POWER_OF_TWO_MIPMAPPED_TEXTURES)
    .union(wgpu::DownlevelFlags::CUBE_ARRAY_TEXTURES)
    .union(wgpu::DownlevelFlags::COMPARISON_SAMPLERS)
    .union(wgpu::DownlevelFlags::INDEPENDENT_BLEND)
    .union(wgpu::DownlevelFlags::MULTISAMPLED_SHADING)
    .union(wgpu::DownlevelFlags::DEPTH_TEXTURE_AND_BUFFER_COPIES)
    .union(wgpu::DownlevelFlags::WEBGPU_TEXTURE_FORMAT_SUPPORT)
    .union(wgpu::DownlevelFlags::BUFFER_BINDINGS_NOT_16_BYTE_ALIGNED)
    .union(wgpu::DownlevelFlags::UNRESTRICTED_INDEX_BUFFER)
    .union(wgpu::DownlevelFlags::DEPTH_BIAS_CLAMP)
    .union(wgpu::DownlevelFlags::VIEW_FORMATS);

impl Tier {
    /// The highest tier `adapter` fully supports.
    pub(crate) fn of(adapter: &wgpu::Adapter) -> Tier {
        let downlevel = adapter.get_downlevel_capabilities();
        let compliant = downlevel.flags.contains(HIGH) && downlevel.shader_model >= wgpu::ShaderModel::Sm5;
        // WebGPU's default limits are the floor `High` code may assume without checking. The two
        // wgpu adds of its own (no WebGPU limit, no use here) stay out of the comparison.
        let floor = wgpu::Limits {
            max_non_sampler_bindings: 0,
            max_buffers_and_acceleration_structures_per_shader_stage: 0,
            ..wgpu::Limits::default()
        };
        let limits = floor.check_limits(&adapter.limits());
        if compliant && limits { Tier::High } else { Tier::Fallback }
    }

    /// The WGSL constants every module starts with: the tier, and whether it is the Flat
    /// variant (`Settings::flat`).
    fn prelude(self, flat: bool) -> String {
        let value = match self {
            Tier::Fallback => 0,
            Tier::High => 1,
        };
        format!(
            "const TIER_FALLBACK: u32 = 0u;\nconst TIER_HIGH: u32 = 1u;\nconst TIER: u32 = {value}u;\nconst FLAT: bool = {flat};\n"
        )
    }
}

use crate::{CloudDetail, EffectDetail};
use std::collections::HashMap;

/// What a module is assembled for beyond its tier: the Flat path and each feature that changes
/// which WGSL it is made of. A feature off leaves its file out (or puts in its stand-in, a few
/// lines that bind nothing), so neither its code nor its bindings are in the program. From the
/// pipelines' [`Want`](crate::pipelines::Want) (`Want::variant`); [`Variant::FULL`] is
/// everything on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Variant {
    /// The Flat path ([`Settings::flat`](crate::Settings::flat)): the prelude's `FLAT`, the
    /// Flat dressings, no weathering.
    pub flat: bool,
    /// How the clouds are drawn (clouds_marched.wgsl, clouds_flat.wgsl, clouds_off.wgsl).
    pub clouds: CloudDetail,
    /// The sun's shadow maps (shadows.wgsl, else shadows_off.wgsl).
    pub shadows: bool,
    /// The sun's shadows soft with the distance to what casts them (shadows_soft.wgsl, `High` only),
    /// else one filter for all of them (shadows_hard.wgsl).
    pub soft: bool,
    /// Ambient occlusion or contact shadows, from the prepass (ao.wgsl, else ao_off.wgsl).
    pub ao: bool,
    /// The light of what is on screen: reflections and bounced light read from the last frame's
    /// picture (screen_light.wgsl, `High` only, with `ao`), else none (screen_light_off.wgsl).
    pub screen: bool,
    /// The shelter map, while rain or snow may fall (shelter.wgsl, else shelter_off.wgsl).
    pub shelter: bool,
    /// The lens's resources at `High` (lens_high.wgsl: the eye's adaptation and the look table),
    /// else the render-pass stand-in every tier can draw (lens_fallback.wgsl). `Fallback` has
    /// only the stand-in, whatever this says.
    pub lens: bool,
    /// How finely effects are drawn (effects_full.wgsl, effects_low.wgsl).
    pub effects: EffectDetail,
    /// Models skinned once a frame in a compute pass and read back by every pass that draws
    /// them (skin_compute.wgsl, `High` only), else in each pass's vertex shader
    /// (skin_vertex.wgsl).
    pub skin: bool,
    /// Static meshes' vertices packed ([`Settings::packed_vertices`](crate::Settings::packed_vertices):
    /// static_mesh/packed.wgsl), else every attribute 32-bit (static_mesh/unpacked.wgsl).
    pub packed: bool,
}

impl Variant {
    /// Everything on, at its best.
    pub const FULL: Variant = Variant {
        flat: false,
        clouds: CloudDetail::Marched,
        shadows: true,
        soft: true,
        ao: true,
        screen: true,
        shelter: true,
        lens: true,
        effects: EffectDetail::Full,
        skin: true,
        packed: true,
    };

    /// These settings' variant, with what `sources` never ask about set as in [`Variant::FULL`]
    /// (but `flat`, which the prelude holds for every module): two variants a module is made the
    /// same from compare equal, so it is compiled once for both.
    fn of_sources(self, tier: Tier, sources: &[Source]) -> Variant {
        let asks = |field: Field| sources.iter().any(|s| s.for_tier(tier) && s.when.field() == Some(field));
        let full = Variant::FULL;
        let lens = self.lens && tier >= Tier::High;
        let skin = self.skin && tier >= Tier::High;
        let soft = self.soft && tier >= Tier::High;
        let screen = self.screen && tier >= Tier::High;
        Variant {
            flat: self.flat,
            clouds: if asks(Field::Clouds) { self.clouds } else { full.clouds },
            shadows: if asks(Field::Shadows) { self.shadows } else { full.shadows },
            soft: if asks(Field::Soft) { soft } else { full.soft },
            ao: if asks(Field::Ao) { self.ao } else { full.ao },
            screen: if asks(Field::Screen) { screen } else { full.screen },
            shelter: if asks(Field::Shelter) { self.shelter } else { full.shelter },
            lens: if asks(Field::Lens) { lens } else { full.lens },
            effects: if asks(Field::Effects) { self.effects } else { full.effects },
            skin: if asks(Field::Skin) { skin } else { full.skin },
            packed: if asks(Field::Packed) { self.packed } else { full.packed },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Flat,
    Clouds,
    Shadows,
    Soft,
    Ao,
    Screen,
    Shelter,
    Lens,
    Effects,
    Skin,
    Packed,
}

/// Which variants a source is part of.
#[derive(Clone, Copy)]
enum When {
    Always,
    Flat(bool),
    /// Any clouds at all (their model, clouds.wgsl).
    Cloudy,
    Clouds(CloudDetail),
    Shadows(bool),
    Soft(bool),
    Ao(bool),
    Screen(bool),
    Shelter(bool),
    Lens(bool),
    Effects(EffectDetail),
    Skin(bool),
    Packed(bool),
}

impl When {
    fn holds(self, v: Variant) -> bool {
        match self {
            When::Always => true,
            When::Flat(on) => v.flat == on,
            When::Cloudy => v.clouds != CloudDetail::Off,
            When::Clouds(detail) => v.clouds == detail,
            When::Shadows(on) => v.shadows == on,
            When::Soft(on) => v.soft == on,
            When::Ao(on) => v.ao == on,
            When::Screen(on) => v.screen == on,
            When::Shelter(on) => v.shelter == on,
            When::Lens(on) => v.lens == on,
            When::Effects(detail) => v.effects == detail,
            When::Skin(on) => v.skin == on,
            When::Packed(on) => v.packed == on,
        }
    }

    fn field(self) -> Option<Field> {
        match self {
            When::Always => None,
            When::Flat(_) => Some(Field::Flat),
            When::Cloudy | When::Clouds(_) => Some(Field::Clouds),
            When::Shadows(_) => Some(Field::Shadows),
            When::Soft(_) => Some(Field::Soft),
            When::Ao(_) => Some(Field::Ao),
            When::Screen(_) => Some(Field::Screen),
            When::Shelter(_) => Some(Field::Shelter),
            When::Lens(_) => Some(Field::Lens),
            When::Effects(_) => Some(Field::Effects),
            When::Skin(_) => Some(Field::Skin),
            When::Packed(_) => Some(Field::Packed),
        }
    }
}

/// One WGSL file a module is assembled from, named so that errors and dumps can say where a
/// line came from.
pub(crate) struct Source {
    // Read only where errors are explained (natively).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    name: &'static str,
    code: &'static str,
    /// The one tier whose modules include it (`None`: every tier's): a tier's own side of a
    /// shared function, or what only it may declare.
    only: Option<Tier>,
    /// The variants whose modules include it.
    when: When,
}

impl Source {
    /// Its WGSL: what was compiled in, or in a native debug build with `INTEGRA_SHADERS` naming this
    /// crate's `src/shaders`, the file there as it is now, so a shader is tuned without a rebuild.
    fn code(&self) -> &'static str {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        if let Some(folder) = std::env::var_os("INTEGRA_SHADERS") {
            let path = std::path::Path::new(&folder).join(self.name);
            let code = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            // Kept for the process's life, as what is compiled in is: a module is assembled once.
            return Box::leak(code.into_boxed_str());
        }
        self.code
    }

    fn for_tier(&self, tier: Tier) -> bool {
        self.only.is_none_or(|t| t == tier)
    }

    fn used(&self, tier: Tier, variant: Variant) -> bool {
        self.for_tier(tier) && self.when.holds(variant)
    }

    const fn when(self, when: When) -> Source {
        Source { when, ..self }
    }
}

macro_rules! wgsl {
    ($file:literal) => {
        Source { name: $file, code: include_str!(concat!("shaders/", $file)), only: None, when: When::Always }
    };
    ($file:literal, $tier:expr) => {
        Source { name: $file, code: include_str!(concat!("shaders/", $file)), only: Some($tier), when: When::Always }
    };
}

// The atmosphere, after common.wgsl in every scene module: its model, and each tier's side of it
// (`High` reads its tables; `Fallback` keeps the analytic sky).
const AIR: Source = wgsl!("air.wgsl");
const AIR_HIGH: Source = wgsl!("air_high.wgsl", Tier::High);
const AIR_FALLBACK: Source = wgsl!("air_fallback.wgsl", Tier::Fallback);
/// The irradiance probes' volume (indirect.rs) at `High`, a stand-in without bindings at
/// `Fallback`: what every module with common.wgsl includes, since `shade_surface` reads it.
const INDIRECT_HIGH: Source = wgsl!("indirect.wgsl", Tier::High);
const INDIRECT_FALLBACK: Source = wgsl!("indirect_fallback.wgsl", Tier::Fallback);
/// The local lights (lights.rs): clustered, with hero shadows, at `High`; the steady few in the
/// scene uniform at `Fallback`. What every module with common.wgsl includes, since
/// `shade_surface` reads them.
const LIGHTS_HIGH: Source = wgsl!("lights_high.wgsl", Tier::High);
const LIGHTS_FALLBACK: Source = wgsl!("lights_fallback.wgsl", Tier::Fallback);
/// Where common.wgsl's noise takes its lattice from: hashed where it is read, or the baked one
/// (baked.rs), for the modules whose surfaces are made of it (`dressed!`).
const NOISE_HASHED: Source = wgsl!("noise_hashed.wgsl");
const NOISE_BAKED: Source = wgsl!("noise_baked.wgsl");
/// What the VFX's emitters and simulated particles both draw their numbers from, before either's
/// own file: the hash, the directions it picks, the curl noise's waves.
const VFX_SAMPLE: Source = wgsl!("vfx_sample.wgsl");

/// What every scene module (one with common.wgsl) is made of before its own files: the shared
/// shading, and each feature's side of it as the variant has it.
macro_rules! scene {
    ($($own:expr),* $(,)?) => {
        scene!(@sources [INDIRECT_HIGH, INDIRECT_FALLBACK, LIGHTS_HIGH, LIGHTS_FALLBACK, NOISE_HASHED], $($own),*)
    };
    (@sources [$($lighting:expr),*], $($own:expr),* $(,)?) => {
        &[
            wgsl!("brdf.wgsl"),
            wgsl!("common.wgsl"),
            // A storm's deck under the clouds, drawn with the sky on every tier.
            wgsl!("storm.wgsl"),
            // The clouds: their model wherever there are any, and how the sky, the sun and the
            // sky's light are drawn with them.
            wgsl!("clouds.wgsl").when(When::Cloudy),
            wgsl!("clouds_marched.wgsl").when(When::Clouds(CloudDetail::Marched)),
            wgsl!("clouds_flat.wgsl").when(When::Clouds(CloudDetail::Flat)),
            wgsl!("clouds_off.wgsl").when(When::Clouds(CloudDetail::Off)),
            wgsl!("shadows.wgsl").when(When::Shadows(true)),
            wgsl!("shadows_off.wgsl").when(When::Shadows(false)),
            wgsl!("shadows_soft.wgsl", Tier::High).when(When::Soft(true)),
            wgsl!("shadows_hard.wgsl").when(When::Soft(false)),
            wgsl!("ao.wgsl").when(When::Ao(true)),
            wgsl!("ao_off.wgsl").when(When::Ao(false)),
            wgsl!("screen_light.wgsl", Tier::High).when(When::Screen(true)),
            wgsl!("screen_light_off.wgsl").when(When::Screen(false)),
            wgsl!("shelter.wgsl").when(When::Shelter(true)),
            wgsl!("shelter_off.wgsl").when(When::Shelter(false)),
            wgsl!("weathered.wgsl").when(When::Flat(false)),
            wgsl!("weathered_flat.wgsl").when(When::Flat(true)),
            wgsl!("tone.wgsl"),
            wgsl!("look.wgsl"),
            AIR,
            AIR_HIGH,
            AIR_FALLBACK,
            $($lighting),*,
            $($own),*
        ]
    };
}

/// The dressings of boxes and meshes: what they share, and the full or the Flat path's.
macro_rules! dressed {
    ($($own:expr),* $(,)?) => {
        scene![@sources [INDIRECT_HIGH, INDIRECT_FALLBACK, LIGHTS_HIGH, LIGHTS_FALLBACK, NOISE_BAKED],
            wgsl!("dress.wgsl"),
            wgsl!("dress_full.wgsl").when(When::Flat(false)),
            wgsl!("dress_flat.wgsl").when(When::Flat(true)),
            wgsl!("decals.wgsl", Tier::High),
            wgsl!("decals_fallback.wgsl", Tier::Fallback),
            $($own),*
        ]
    };
}

/// The tags pass's module (tags.rs): the model module's files, the guides', then tags.wgsl and
/// how it reads the scene's depth.
macro_rules! tagged {
    ($depth:expr) => {
        scene![
            wgsl!("skin.wgsl"),
            wgsl!("draw.wgsl"),
            wgsl!("surface/mapped.wgsl"),
            wgsl!("model.wgsl"),
            wgsl!("skin_vertex.wgsl").when(When::Skin(false)),
            wgsl!("skin_compute.wgsl", Tier::High).when(When::Skin(true)),
            wgsl!("hair.wgsl"),
            wgsl!("strands.wgsl"),
            wgsl!("guides.wgsl"),
            wgsl!("tags.wgsl", Tier::High),
            $depth,
        ]
    };
}

/// How finely effects are drawn: their noise's octaves and the samples their shapes take.
const EFFECTS_FULL: Source = wgsl!("effects_full.wgsl").when(When::Effects(EffectDetail::Full));
const EFFECTS_LOW: Source = wgsl!("effects_low.wgsl").when(When::Effects(EffectDetail::Low));

const POST: &[Source] = &[
    wgsl!("hdr.wgsl"),
    wgsl!("tone.wgsl"),
    wgsl!("look.wgsl"),
    wgsl!("contact.wgsl"),
    wgsl!("post.wgsl"),
    wgsl!("occlusion.wgsl"),
    wgsl!("lens_fallback.wgsl").when(When::Lens(false)),
    wgsl!("lens_high.wgsl", Tier::High).when(When::Lens(true)),
];

/// Every shader module the renderer makes, by label, with the tiers it is made for and the files
/// it is assembled from in order (each file's own tier and variant permitting). The one list
/// both the renderer and [`shaders`] read, so a dump is exactly what the GPU is given. A label
/// may appear once per tier, with sources of its own for each.
const MODULES: &[(&str, &[Tier], &[Source])] = &[
    ("mipmaps", BOTH, &[wgsl!("mipmaps.wgsl")]),
    (
        "mesh directional clear",
        BOTH,
        // Keep the scene layout switches in the pipeline key, even though
        // reachability drops their unused functions and texture declarations.
        scene![
            wgsl!("surface/mapped.wgsl"),
            wgsl!("static_mesh.wgsl"),
            wgsl!("static_mesh/packed.wgsl").when(When::Packed(true)),
            wgsl!("static_mesh/unpacked.wgsl").when(When::Packed(false)),
            wgsl!("mesh_directional.wgsl"),
        ],
    ),
    (
        "mesh directional",
        BOTH,
        scene![@sources [wgsl!("indirect_fallback.wgsl"), wgsl!("lights_off.wgsl"), NOISE_HASHED],
            wgsl!("surface/mapped.wgsl"),
            wgsl!("static_mesh.wgsl"),
            wgsl!("static_mesh/packed.wgsl").when(When::Packed(true)),
            wgsl!("static_mesh/unpacked.wgsl").when(When::Packed(false)),
        ],
    ),
    (
        "mesh plain",
        BOTH,
        scene![
            wgsl!("surface/mapped.wgsl"),
            wgsl!("static_mesh.wgsl"),
            wgsl!("static_mesh/packed.wgsl").when(When::Packed(true)),
            wgsl!("static_mesh/unpacked.wgsl").when(When::Packed(false)),
        ],
    ),
    ("scene", BOTH, dressed![wgsl!("scene.wgsl")]),
    (
        "static mesh",
        BOTH,
        dressed![
            wgsl!("surface/mapped.wgsl"),
            wgsl!("static_mesh.wgsl"),
            wgsl!("leaf_cards.wgsl"),
            // The map's ground read from its bake (ground_cache.rs).
            wgsl!("land.wgsl", Tier::High),
            // Its waterfalls (`Shading::Fall`).
            wgsl!("static_mesh/falls.wgsl"),
            // Shattered meshes (shatter.rs): their pieces' motion, and how they are drawn.
            wgsl!("shatter_motion.wgsl"),
            wgsl!("static_mesh/shatter.wgsl"),
            // Its vertices as uploaded (static_mesh.rs, *Vertex formats*).
            wgsl!("static_mesh/packed.wgsl").when(When::Packed(true)),
            wgsl!("static_mesh/unpacked.wgsl").when(When::Packed(false)),
            // Water over the scene's copy and its depth pyramid (water.rs).
            wgsl!("hdr.wgsl", Tier::High),
            wgsl!("water_high.wgsl", Tier::High),
            // Impostors (impostor.rs).
            wgsl!("impostor.wgsl"),
        ]
    ),
    (
        "model",
        BOTH,
        scene![
            wgsl!("skin.wgsl"),
            wgsl!("draw.wgsl"),
            wgsl!("surface/mapped.wgsl"),
            wgsl!("model.wgsl"),
            wgsl!("skin_vertex.wgsl").when(When::Skin(false)),
            wgsl!("skin_compute.wgsl", Tier::High).when(When::Skin(true)),
            wgsl!("hair.wgsl"),
            wgsl!("strands.wgsl"),
        ]
    ),
    // Compute skinning (skinning.rs): compute, so `High` only.
    ("skin", &[Tier::High], &[wgsl!("skin.wgsl"), wgsl!("draw.wgsl"), wgsl!("skin_pass.wgsl")]),
    // The VFX's emitters expanded into sprites (vfx_emit.rs): compute, so `High` only.
    ("vfx emit", &[Tier::High], &[VFX_SAMPLE, wgsl!("vfx_emit.wgsl")]),
    // The VFX's simulated particles stepped (vfx_sim.rs): compute, so `High` only.
    ("vfx sim", &[Tier::High], &[VFX_SAMPLE, wgsl!("vfx_sim.wgsl")]),
    ("sky", BOTH, scene![wgsl!("sky.wgsl")]),
    // The sky's clouds carried over between frames (clouds.rs): `High` only, with marched clouds.
    ("clouds", &[Tier::High], scene![wgsl!("clouds_reuse.wgsl").when(When::Clouds(CloudDetail::Marched))]),
    ("blades", BOTH, scene![wgsl!("blades.wgsl")]),
    ("guides", BOTH, scene![wgsl!("guides.wgsl")]),
    ("particles", BOTH, scene![EFFECTS_FULL, EFFECTS_LOW, wgsl!("particles.wgsl")]),
    ("effects", BOTH, scene![EFFECTS_FULL, EFFECTS_LOW, wgsl!("effects.wgsl")]),
    // Textured effects (vfx.rs): flipbooks, ribbons, parametric meshes, as the scene draws them;
    // and as distortions (`High`, with `Settings::distortion`: distortion.rs).
    ("vfx", BOTH, scene![EFFECTS_FULL, EFFECTS_LOW, wgsl!("vfx.wgsl"), wgsl!("vfx_draw.wgsl")]),
    (
        crate::distortion::MODULE,
        &[Tier::High],
        scene![EFFECTS_FULL, EFFECTS_LOW, wgsl!("vfx.wgsl"), wgsl!("vfx_distort.wgsl"), wgsl!("vfx_distort_depth.wgsl"), wgsl!("trails.wgsl"), wgsl!("trails_distort.wgsl")]
    ),
    (
        crate::distortion::MODULE_MSAA,
        &[Tier::High],
        scene![EFFECTS_FULL, EFFECTS_LOW, wgsl!("vfx.wgsl"), wgsl!("vfx_distort.wgsl"), wgsl!("vfx_distort_depth_msaa.wgsl"), wgsl!("trails.wgsl"), wgsl!("trails_distort.wgsl")]
    ),
    // What blades leave in the air (trails.rs), drawn among the VFX and sharing their light.
    (
        "trails",
        BOTH,
        scene![@sources [INDIRECT_HIGH, INDIRECT_FALLBACK, LIGHTS_HIGH, LIGHTS_FALLBACK, NOISE_BAKED],
            EFFECTS_FULL,
            EFFECTS_LOW,
            wgsl!("vfx.wgsl"),
            wgsl!("trails.wgsl"),
        ],
    ),
    // Volumes marched per pixel (`High`, with `Settings::vfx_volumes`: volume.rs), at half
    // resolution, reading that target's depth.
    (
        crate::volume::MODULE,
        &[Tier::High],
        scene![EFFECTS_FULL, EFFECTS_LOW, wgsl!("vfx.wgsl"), wgsl!("vfx_volume.wgsl"), wgsl!("vfx_volume_depth.wgsl")]
    ),
    // The tags pass (tags.rs, `Settings::tags`): models and guides placed and cut as their own
    // passes place and cut them, tested against the scene's depth; `High` only (tooling), one
    // module per depth buffer kind.
    (crate::tags::MODULE, &[Tier::High], tagged![wgsl!("tags_depth.wgsl", Tier::High)]),
    (crate::tags::MODULE_MSAA, &[Tier::High], tagged![wgsl!("tags_depth_msaa.wgsl", Tier::High)]),
    ("weather", BOTH, scene![wgsl!("weather.wgsl")]),
    // The soft sprites drawn at half resolution: the scene's depth brought to it, and laid back
    // (soft_half.rs); one module per depth buffer kind, multisampled only at `High`.
    (crate::soft_half::MODULE, BOTH, &[wgsl!("soft_half.wgsl"), wgsl!("soft_half_depth.wgsl")]),
    (crate::soft_half::MODULE_MSAA, &[Tier::High], &[wgsl!("soft_half.wgsl"), wgsl!("soft_half_depth_msaa.wgsl")]),
    // The atmosphere's tables and the volumetric light (air.rs): compute, so `High` only.
    // The volume binds the shadow map whatever the settings (its light says whether there is one),
    // so a variant without shadows has the map's file too.
    ("air", &[Tier::High], scene![wgsl!("shadows.wgsl").when(When::Shadows(false)), wgsl!("air_luts.wgsl")]),
    // The water's depth pyramid (water.rs): compute, so `High` only; one module per depth buffer
    // kind (single-sampled or multisampled).
    ("water depth", &[Tier::High], &[wgsl!("water_depth.wgsl"), wgsl!("water_hiz.wgsl")]),
    ("water depth msaa", &[Tier::High], &[wgsl!("water_depth_msaa.wgsl"), wgsl!("water_hiz.wgsl")]),
    // The composite and the passes around it; the lens (post.rs) as the variant has it: the eye's
    // adaptation and the look table at `High`, their render-pass stand-ins elsewhere.
    ("post", BOTH, POST),
    ("post still", BOTH, POST),
    ("exposure", &[Tier::High], &[wgsl!("hdr.wgsl"), wgsl!("look.wgsl"), wgsl!("exposure.wgsl")]),
    // The light on screen (screen_light.rs): the occlusion and bounced light gathered, and the
    // picture kept for the next frame.
    (crate::screen_light::MODULE, &[Tier::High], &[wgsl!("contact.wgsl"), wgsl!("screen_gather.wgsl")]),
    // The sky's environment map (environment.rs): compute, so `High` only.
    (crate::environment::MODULE, &[Tier::High], scene![wgsl!("environment.wgsl")]),
    // What moves blurred along its way (motion_blur.rs).
    (crate::motion_blur::MODULE, &[Tier::High], &[wgsl!("motion_blur.wgsl")]),
    // Temporal anti-aliasing and upscaling (temporal.rs): the resolve, and the models' motion.
    (crate::temporal::MODULE, &[Tier::High], &[wgsl!("hdr.wgsl"), wgsl!("temporal.wgsl")]),
    (crate::temporal::VELOCITY_MODULE, &[Tier::High], &[wgsl!("velocity.wgsl")]),
    ("ui", BOTH, &[wgsl!("ui.wgsl")]),
    // GPU-driven culling and its depth pyramid (cull.rs): compute, so `High` only.
    ("cull", &[Tier::High], &[wgsl!("cull.wgsl")]),
    ("hiz", &[Tier::High], &[wgsl!("hiz.wgsl")]),
    // An impostor's atlas levels (impostor.rs, mipmaps.rs).
    ("impostor mips", BOTH, &[wgsl!("impostor_mips.wgsl")]),
    // What the shadow cache restores and clears (shadow_cache.rs).
    ("shadow cache", BOTH, &[wgsl!("shadow_cache.wgsl")]),
    // The map's ground baked (ground_cache.rs): the static mesh module's ground, unlit.
    (
        crate::ground_cache::MODULE,
        &[Tier::High],
        dressed![
            wgsl!("surface/mapped.wgsl"),
            wgsl!("static_mesh.wgsl"),
            wgsl!("static_mesh/packed.wgsl").when(When::Packed(true)),
            wgsl!("static_mesh/unpacked.wgsl").when(When::Packed(false)),
            wgsl!("land_bake.wgsl", Tier::High),
        ],
    ),
    // The leaf cards' shapes, baked once (leaf_cards.rs): common.wgsl for the hash they are drawn
    // from (only what the bake reaches is kept).
    ("leaf cards", BOTH, &[wgsl!("common.wgsl"), wgsl!("leaf_cards.wgsl"), wgsl!("leaf_bake.wgsl")]),
];

const BOTH: &[Tier] = &[Tier::Fallback, Tier::High];

fn sources(tier: Tier, label: &str) -> &'static [Source] {
    MODULES
        .iter()
        .find(|(l, tiers, _)| *l == label && tiers.contains(&tier))
        .map(|(_, _, s)| *s)
        .unwrap_or_else(|| panic!("no shader module `{label}` at {tier:?}"))
}

/// What a module labelled `label` is made of for `variant`: the variant reduced to what its
/// sources ask about (see `Variant::of_sources`), the key a module is cached by.
pub(crate) fn module_variant(tier: Tier, label: &str, variant: Variant) -> Variant {
    variant.of_sources(tier, sources(tier, label))
}

/// Every shader module as the renderer assembles it for `tier` and `variant`: `(label, WGSL)`,
/// in a fixed order. For tools that check or measure shaders outside the renderer
/// (`scripts/check-wgsl.mjs` compiles them in a browser's WebGPU, whose rules are stricter than
/// naga's in places, e.g. uniformity in fragment shaders; `examples/wgsl` dumps them).
pub fn shaders(tier: Tier, variant: Variant) -> Vec<(&'static str, String)> {
    MODULES
        .iter()
        .filter(|(_, tiers, _)| tiers.contains(&tier))
        .map(|(label, _, sources)| (*label, assemble(tier, variant, label, sources).code))
        .collect()
}

/// The module labelled `label` (one of [`MODULES`]) for `tier` and `variant`: see [`assemble`].
/// Every module the renderer makes goes through here.
///
/// Natively a module that does not compile is a bug in this crate's WGSL, so it panics, but
/// with the error placed in the file it came from (`guides.wgsl:12:5`) rather than in the
/// assembled module, instead of leaving it to wgpu's uncaptured-error panic. In a browser,
/// compilation is asynchronous and the browser reports it.
pub(crate) fn shader_module(device: &wgpu::Device, tier: Tier, label: &str, variant: Variant) -> wgpu::ShaderModule {
    sized_shader_module(device, tier, label, variant).0
}

/// [`shader_module`], with its bytes of WGSL.
pub(crate) fn sized_shader_module(
    device: &wgpu::Device,
    tier: Tier,
    label: &str,
    variant: Variant,
) -> (wgpu::ShaderModule, usize) {
    let assembled = assemble(tier, variant, label, sources(tier, label));
    #[cfg(not(target_arch = "wasm32"))]
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(assembled.code.as_str().into()),
    });
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(error) = resolved(scope.pop()) {
        panic!("{}", explain(label, tier, variant, &assembled, &error.to_string()));
    }
    (module, assembled.code.len())
}

/// The bytes of WGSL the module labelled `label` is for `tier` and `variant`
/// ([`Renderer::footprint`](crate::Renderer::footprint)).
pub(crate) fn module_bytes(tier: Tier, label: &str, variant: Variant) -> usize {
    module_code(tier, label, variant).len()
}

/// The WGSL of the module labelled `label` for `tier` and `variant`, as the GPU is given it.
pub(crate) fn module_code(tier: Tier, label: &str, variant: Variant) -> String {
    assemble(tier, variant, label, sources(tier, label)).code
}

/// Natively, wgpu settles an error scope when it is popped, so its future is ready at once.
#[cfg(not(target_arch = "wasm32"))]
fn resolved<T>(future: impl Future<Output = Option<T>>) -> Option<T> {
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match std::pin::pin!(future).poll(&mut context) {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => None,
    }
}

/// A shader error, readable: which module, tier and variant, wgpu's own report, and every place
/// it names in the assembled module (`wgsl:LINE:COL`) translated to the file and line it came
/// from.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn explain(label: &str, tier: Tier, variant: Variant, assembled: &Assembled, error: &str) -> String {
    let lines: Vec<&str> = assembled.code.lines().collect();
    let mut places = Vec::new();
    let mut rest = error;
    while let Some(at) = rest.find("wgsl:") {
        rest = &rest[at + 5..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let Ok(line) = digits.parse::<usize>() else { continue };
        let column: String =
            rest[digits.len()..].strip_prefix(':').unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
        if let Some(Some((file, source_line))) = assembled.origins.get(line.wrapping_sub(1)) {
            let place = format!(
                "  {file}:{source_line}{}: {}",
                if column.is_empty() { String::new() } else { format!(":{column}") },
                lines.get(line - 1).map(|l| l.trim()).unwrap_or("")
            );
            if !places.contains(&place) {
                places.push(place);
            }
        }
    }
    let mut message =
        format!("WGSL module `{label}` ({tier:?} tier, {variant:?}) does not compile:\n{}", error.trim_end());
    if !places.is_empty() {
        message.push_str("\nin crates/render/src/:\n");
        message.push_str(&places.join("\n"));
    }
    message
}

fn is_directive(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("enable ") || line.starts_with("requires ") || line.starts_with("diagnostic(")
}

/// A module's WGSL and, for every line of it, the file and line it came from (`None` for the
/// tier's constants).
struct Assembled {
    code: String,
    origins: Vec<Option<(&'static str, usize)>>,
}

/// The WGSL of a module for `tier` and `variant`: every used source's directives (once each, in
/// order), the tier's constants, then the declarations of the used sources, in order, that its
/// entry points reach (`reached`), without comments or blank lines.
fn assemble(tier: Tier, variant: Variant, label: &str, sources: &[Source]) -> Assembled {
    // Only `High` has the lens's resources, compute skinning, soft shadows and the light on screen.
    let high = tier >= Tier::High;
    let variant = Variant {
        lens: variant.lens && high,
        skin: variant.skin && high,
        soft: variant.soft && high,
        screen: variant.screen && high,
        ..variant
    };
    let sources: Vec<&Source> = sources.iter().filter(|s| s.used(tier, variant)).collect();
    let mut directives: Vec<(&str, (&'static str, usize))> = Vec::new();
    let mut body: Vec<(&str, (&'static str, usize))> = Vec::new();
    for source in &sources {
        for (n, line) in source.code().lines().enumerate() {
            if is_directive(line) {
                if !directives.iter().any(|(d, _)| *d == line.trim()) {
                    directives.push((line.trim(), (source.name, n + 1)));
                }
            } else {
                body.push((line, (source.name, n + 1)));
            }
        }
    }
    let mut code = String::new();
    let mut origins = Vec::new();
    for (directive, origin) in directives {
        code.push_str(directive);
        code.push('\n');
        origins.push(Some(origin));
    }
    for line in tier.prelude(variant.flat).lines() {
        code.push_str(line);
        code.push('\n');
        origins.push(None);
    }
    let lines: Vec<&str> = body.iter().map(|(l, _)| *l).collect();
    // Narrow the roots for the common plain geometry and final composite. Keep the
    // complete modules for prewarming and for the more elaborate materials and effects.
    let entries: Option<&[&str]> = match label {
        "mesh directional clear" => Some(&["vs_plain", "vs_plain_merged", "fs_mesh_directional"]),
        "mesh plain" | "mesh directional" => Some(&[
            "vs_mesh",
            "vs_merged_plain",
            "vs_mesh_shadow",
            "vs_rigid_shadow",
            "vs_merged_plain_shadow",
            "fs_mesh",
            "fs_mesh_clear",
            "fs_mesh_prepass",
        ]),
        "post still" => Some(&["vs_full", "fs_composite_still"]),
        crate::ground_cache::MODULE => Some(&["cs_land"]),
        _ => None,
    };
    for (keep, (line, origin)) in reached(&lines, entries).into_iter().zip(&body) {
        let line = code_of(line).trim_end();
        if keep && !line.trim().is_empty() {
            code.push_str(line);
            code.push('\n');
            origins.push(Some(*origin));
        }
    }
    Assembled { code, origins }
}

/// A line without its comment (WGSL has no string literals, so `//` always starts one).
fn code_of(line: &str) -> &str {
    line.find("//").map_or(line, |at| &line[..at])
}

/// Which of a module's `lines` (no directives) to keep: the module-scope declarations its entry
/// points (and `const_assert`s) reach, by name, through every declaration they name, and
/// nothing else. A declaration names another wherever that one's identifier appears in it, so
/// what is kept is a superset of what is used (a field or local spelt like a function keeps
/// that function), never less. WGSL declarations may come in any order, so dropping one moves
/// nothing.
fn reached(lines: &[&str], entries: Option<&[&str]>) -> Vec<bool> {
    struct Item {
        lines: std::ops::Range<usize>,
        name: Option<String>,
        root: bool,
    }
    let mut items: Vec<Item> = Vec::new();
    let mut start = None;
    let mut depth = 0i32;
    for (i, line) in lines.iter().enumerate() {
        let code = code_of(line).trim();
        if start.is_none() {
            if code.is_empty() {
                continue;
            }
            start = Some(i);
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        if depth == 0 && (code.ends_with(';') || code.ends_with('}')) {
            let range = start.take().unwrap()..i + 1;
            let text: String = lines[range.clone()].iter().map(|l| code_of(l)).collect::<Vec<_>>().join("\n");
            let words: Vec<&str> = identifiers(&text).collect();
            let entry = text.contains("@vertex") || text.contains("@fragment") || text.contains("@compute");
            // The declared name: the identifier after the first declaring keyword (attributes'
            // own words, `@group(0)`'s, come before it).
            let name = words
                .iter()
                .position(|w| matches!(*w, "fn" | "struct" | "const" | "var" | "alias" | "override"))
                .and_then(|at| {
                    // `var<uniform>`'s address space comes between `var` and its name.
                    let after = &words[at + 1..];
                    let skip = if words[at] == "var" && text.contains("var<") {
                        let inside = text[text.find("var<").unwrap()..].split('>').next().unwrap_or("");
                        identifiers(inside).count() - 1
                    } else {
                        0
                    };
                    after.get(skip).map(|w| w.to_string())
                });
            let entry = entry && entries.is_none_or(|roots| name.as_deref().is_some_and(|n| roots.contains(&n)));
            items.push(Item { lines: range, root: entry || words.first() == Some(&"const_assert"), name });
        }
    }
    assert!(start.is_none(), "a module-scope declaration is not closed");
    let by_name: HashMap<&str, usize> =
        items.iter().enumerate().filter_map(|(i, item)| item.name.as_deref().map(|n| (n, i))).collect();
    let mut kept = vec![false; items.len()];
    let mut stack: Vec<usize> = (0..items.len()).filter(|&i| items[i].root).collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut kept[i], true) {
            continue;
        }
        for line in &lines[items[i].lines.clone()] {
            for word in identifiers(code_of(line)) {
                if let Some(&j) = by_name.get(word)
                    && !kept[j]
                {
                    stack.push(j);
                }
            }
        }
    }
    let mut keep = vec![false; lines.len()];
    for (item, kept) in items.iter().zip(kept) {
        if kept {
            keep[item.lines.clone()].fill(true);
        }
    }
    keep
}

/// The identifiers (and keywords) in `code`.
fn identifiers(code: &str) -> impl Iterator<Item = &str> {
    code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreached_declarations_are_left_out() {
        let code = [
            "// a comment",
            "const A: f32 = 1.0; // trailing",
            "const B: f32 = 2.0;",
            "struct S {",
            "    a: f32,",
            "};",
            "@group(0) @binding(0) var<uniform> u: S;",
            "@group(0) @binding(1) var<uniform> unused: S;",
            "fn helper() -> f32 {",
            "    return A + u.a;",
            "}",
            "fn dead() -> f32 { return B; }",
            "@fragment",
            "fn fs() -> @location(0) vec4<f32> {",
            "    return vec4<f32>(helper());",
            "}",
        ];
        let keep = reached(&code, None);
        let kept: Vec<&str> = code.iter().zip(keep).filter(|(_, k)| *k).map(|(l, _)| *l).collect();
        assert!(kept.contains(&"const A: f32 = 1.0; // trailing"));
        assert!(kept.contains(&"@group(0) @binding(0) var<uniform> u: S;"));
        assert!(kept.contains(&"struct S {"));
        assert!(!kept.iter().any(|l| l.contains("unused") || l.contains("dead") || l.contains("const B")));
        assert!(!kept.contains(&"// a comment"));
    }

    /// Every variant of every module the pipelines are built from (the others are only ever
    /// made whole, `Variant::FULL`) assembles to WGSL naga accepts, so no combination of
    /// settings names a function a variant left out.
    #[test]
    fn every_variant_parses() {
        const VARIED: &[&str] = &[
            "scene",
            "static mesh",
            "mesh plain",
            "mesh directional",
            "mesh directional clear",
            "post still",
            "model",
            "sky",
            "post",
            "blades",
            "guides",
            "particles",
            "effects",
            "vfx",
            "vfx distortion",
            "vfx distortion msaa",
            "trails",
            "vfx volumes",
            "vfx volumes msaa",
            "weather",
            "tags",
            "tags msaa",
        ];
        for tier in [Tier::Fallback, Tier::High] {
            let mut seen = std::collections::HashSet::new();
            for variant in all_variants() {
                for (label, _, sources) in MODULES.iter().filter(|(_, tiers, _)| tiers.contains(&tier)) {
                    let variant = if VARIED.contains(label) { variant } else { Variant::FULL };
                    if !seen.insert((*label, variant.of_sources(tier, sources))) {
                        continue;
                    }
                    let code = assemble(tier, variant, label, sources).code;
                    let module = naga::front::wgsl::parse_str(&code)
                        .unwrap_or_else(|e| panic!("{label} at {tier:?}, {variant:?}: {}", e.emit_to_string(&code)));
                    let mut validator =
                        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
                    validator
                        .validate(&module)
                        .unwrap_or_else(|e| panic!("{label} at {tier:?}, {variant:?}: {}", e.emit_to_string(&code)));
                }
            }
        }
    }

    /// Every module a tool is given ([`shaders`]) compiles, whatever is switched off: those the
    /// renderer only makes whole as well.
    #[test]
    fn every_module_a_tool_is_given_parses_with_any_feature_off() {
        let full = Variant::FULL;
        let plain = Variant {
            flat: false,
            clouds: CloudDetail::Off,
            shadows: false,
            soft: false,
            ao: false,
            screen: false,
            shelter: false,
            lens: false,
            effects: EffectDetail::Low,
            skin: false,
            packed: false,
        };
        let variants = [
            Variant { flat: true, ..full },
            Variant { clouds: CloudDetail::Off, ..full },
            Variant { shadows: false, ..full },
            Variant { soft: false, ..full },
            Variant { ao: false, screen: false, ..full },
            Variant { screen: false, ..full },
            Variant { shelter: false, ..full },
            Variant { lens: false, ..full },
            Variant { effects: EffectDetail::Low, ..full },
            Variant { skin: false, ..full },
            Variant { packed: false, ..full },
            plain,
            Variant { flat: true, ..plain },
        ];
        for tier in [Tier::Fallback, Tier::High] {
            for variant in variants {
                for (label, code) in shaders(tier, variant) {
                    naga::front::wgsl::parse_str(&code)
                        .unwrap_or_else(|e| panic!("{label} at {tier:?}, {variant:?}: {}", e.emit_to_string(&code)));
                }
            }
        }
    }

    fn all_variants() -> Vec<Variant> {
        let mut out = Vec::new();
        for flat in [false, true] {
            for clouds in [CloudDetail::Off, CloudDetail::Flat, CloudDetail::Marched] {
                for bits in 0..256u32 {
                    for effects in [EffectDetail::Low, EffectDetail::Full] {
                        out.push(Variant {
                            skin: bits & 16 != 0,
                            packed: bits & 32 != 0,
                            soft: bits & 64 != 0,
                            screen: bits & 128 != 0,
                            flat,
                            clouds,
                            shadows: bits & 1 != 0,
                            ao: bits & 2 != 0,
                            shelter: bits & 4 != 0,
                            lens: bits & 8 != 0,
                            effects,
                        });
                    }
                }
            }
        }
        out
    }
}
