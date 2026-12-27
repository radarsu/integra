//! # integra-render
//!
//! integra's own renderer, written directly against wgpu (the GPU API layer; no engine or scene
//! library underneath). It draws **boxes and spheres** (instanced: level geometry, props,
//! projectiles; a box can be dressed with a procedural [`Pattern`]: paving, masonry, planks,
//! rock, plaster, roof tiles, thatch…), **static meshes** the caller builds (terrain, water,
//! scenery, buildings dressed with the same patterns as boxes: a colour per vertex, uploaded
//! once with [`Renderer::upload_mesh`], or a baked model in its rest pose with
//! [`Renderer::upload_baked_mesh`], or a scan with surface maps of its own,
//! [`Renderer::upload_textured_mesh`]: see `scenery`; packed for the GPU as they are uploaded,
//! [`Settings::packed_vertices`]), **ground cover** (fields of grass blades,
//! [`Renderer::upload_blades`]: each blade built in the vertex shader from one compact instance,
//! swaying in the wind, thinned out with distance; see [`Blades`]) and **baked models**
//! (`integra-model`: skinned on the GPU, with SVG decals and, where a model brings them, base
//! colour / normal / ORM textures), onto a window/canvas surface or, for tools and tests, into an
//! image read back to the CPU ([`Renderer::headless`]).
//!
//! Into the scene go **particles** ([`Frame::particles`]: a flat list of [`Particle`]s each
//! frame): soft sprites for what explosions and crashes throw about (fire and flashes, smoke,
//! steam and dust, sparks, spray, shockwave rings; see [`Sprite`]), each a quad built in the
//! vertex shader facing the eye (or lying in a plane, or stretched along its motion) with its
//! shape drawn procedurally, sorted back to front, depth-tested, blended from purely additive
//! light to an opaque over (`particles`). Particles and effect particles together are held to
//! the frame's **fill** ([`Settings::fill`], `fill`): what cannot be seen is not drawn, and past
//! the budget sprites alike are thinned, those kept standing in for the rest.
//!
//! **Effects** ([`Frame::effects`], see `effects`) draw what the elements look like: **patches**
//! of surface draped over the ground cell by cell with organic, noisy outlines (puddles
//! mirroring the sky, oil with a rainbow sheen, frosted and cracked ice, bubbling venom, glowing
//! beds of embers, scorched earth, drifts of snow, current crawling over water), **effect
//! particles** ([`EffectParticle`], shaded procedurally: turbulent flame sheets, lit rolling
//! smoke and steam, embers, glows, jagged arcs, branching lightning bolts, drops, bubbles, ice
//! shards), up to **local lights** ([`PointLight`]s and [`Lamp`]s, `lights`: clustered at `High`,
//! the steady few at `Fallback`) that every surface, the grass, the smoke and the mist are lit by
//! (fires flickering, lanterns and lit windows, lightning flashing), a **veil** that fills the
//! view of a camera standing in a cloud, and **burns**: where the grass is burnt to stubble or
//! burning at its tips.
//!
//! **Weather** ([`Frame::weather`], see `weather`): rain streaks and snowflakes falling around
//! the camera, built in the vertex shader from nothing but their instance index (no buffers) in
//! nested boxes anchored in the world, so they stay put as the camera moves and never pop; what
//! the weather leaves on what is out in it (wet ground, rock, bark and boxes darker and glossier,
//! pooling into mirrors on the flat and ringing with the rain; snow lying on what faces up, with
//! a ragged edge and glints; grass whitened and bowed; rain rings on water); and a lightning
//! flash lighting the sky, the air and everything under it. What is "out in it" is the **shelter
//! map**, a top-down depth map of the opaque scene around the camera: nothing falls under a
//! roof, and nothing under it gets wet or snowed on.
//!
//! Over the scene go **guides** ([`Frame::guides`], built with a [`GuideMesh`]): translucent,
//! glowing shapes that show what an action would do before it is done (an aiming lane, the area
//! an effect reaches, a placement footprint), depth-tested; those that ask to be followed past
//! what hides them (an aiming lane) are drawn faint and hatched there. What lies on the ground is
//! a stroke of a brush on it, lit by the scene and behind whatever stands there; and the marks of
//! one picture share it ([`GuideMesh::settle`]): the most urgent shows, the rest give way (`guides`).
//!
//! It also draws **UI** (`integra-ui` paints: rounded boxes, bars, rings, text and icons) over
//! the finished frame, in its own pass ([`Frame::ui`]).
//!
//! Besides its own picture it draws **insets** ([`Inset`], `inset`): small pictures of their own
//! (a figure standing on a page's sheet), on a canvas of their own or into an image, sharing
//! everything uploaded and built, transparent where nothing is drawn, and changing nothing the
//! renderer's own frames draw.
//!
//! A frame goes through:
//!
//! ```text
//! skinning      ── (High, `Settings::compute_skinning`) every model drawn this frame skinned once
//!                  in a compute pass; every pass below reads its skinned vertices
//! ground        ── (High, `Settings::ground_cache`) what the camera's move uncovered of the map's
//!                  ground worked out once, for the scene to read (`ground_cache`)
//! shadow atlas  ── sun's cascaded shadow maps (up to 4, stable: texel-snapped spheres, the far
//!                  ones held while the view stays in them); static casters kept in a cache of
//!                  their own, restored where needed, moving ones drawn over them; one drawn for
//!                  this frame alone, no more of it than the frame looks up (`shadow::Receivers`)
//! shelter map   ── (weather only, made when it first falls) the opaque scene around the camera
//!                  seen from straight above
//! hero shadows  ── (High, `Settings::hero_shadows`) a few lamps' views, a tile of a small atlas
//!                  each (kept while its lamp and casters stand still)
//! prepass       ── half-resolution view normals + depth ─► visibility-bitmask ambient occlusion
//!                  and contact shadows ─► their blur over each pixel's own surface (`occlusion.wgsl`)
//!                  (High: what GPU culling keeps of the camera's view, `cull`)
//! clouds        ── (High, `Settings::cloud_reuse`) the sky's clouds marched at half resolution,
//!                  a quarter of its pixels a frame on a 2×2 schedule, the rest carried over from
//!                  the frame before where the camera's turn moved them (`clouds`)
//! scene (HDR)   ── first the ground's, the foliage's and solid scans' depth alone
//!                  (`Settings::depth_first`), then static meshes solid occluders first and the
//!                  ground last, each shaded only where nothing nearer hides it: what leaves out
//!                  no fragment through pipelines that cannot (`static_mesh`, *Solid draws*), and
//!                  (High, natively) a page's chunks only where the prepass does not hide them;
//!                  physically based shading (GGX, Burley, wrapped subsurface, sheen, strands),
//!                  sky light from spherical harmonics + prefiltered sky reflections, local
//!                  lights (their cluster's at High, hero shadows), fog (and the veil of a cloud
//!                  the camera is in), optional ink outlines, hair (strands: eye-facing ribbons
//!                  grown from a groom, level of detail by share, solid bodies with partial
//!                  tips; cards: alpha to coverage; Marschner fibre shading with a deep-opacity
//!                  stand-in), grass (burnt where the burns say), then the sky (over the
//!                  half-resolution clouds where carried over), effect patches on the ground,
//!                  water, waterfalls (`Shading::Fall`: blended over it), panes of glass (boxes
//!                  of `Pattern::Glass`: blended, no depth, in no shadow or prepass), every soft
//!                  sprite in one back-to-front order (particles, effect particles, the VFX's
//!                  flipbooks, ribbons and shapes, (High) its volumes marched per pixel,
//!                  `volume`: `soft_order`; soft
//!                  against the prepass depth), rain and snow (procedural instances, faded under
//!                  what is overhead), (High) the distortions bending a copy of all of it
//!                  (`distortion`), guides; 4× MSAA (or, temporally, one jittered sample a
//!                  pixel) into a float target. The flipbooks and the
//!                  volumes may be drawn at half resolution and laid back where the order puts them
//!                  (`soft_half`); fog from effects is part of the volumetric light (High, `air`)
//! tags          ── (High, `Settings::tags`: tooling) the tagged models and guides in view drawn
//!                  where they are as near as the scene's depth, the caller's numbers into an image
//!                  of their own (`tags`)
//! light on screen ── (High, `Settings::bounce`, `Settings::surface_reflections`: `screen_light`)
//!                  before the scene, over the prepass: how open each place is and the light the
//!                  last picture throws onto it; the scene then reflects that picture where a
//!                  ray finds it, and the sky's map (`environment`) where none does
//! temporal      ── (High, `Settings::temporal`) the skinned models' motion over the scene's
//!                  depth, then the frame resolved at the output's size into the history
//!                  (`temporal`): what follows reads the resolved picture
//! motion blur   ── (High, `Settings::motion_blur`) the resolved picture dragged along its motion
//!                  (`motion_blur`)
//! exposure      ── (High) the HDR image metered: a luminance histogram, the eye adapting, and
//!                  each part of the picture's own brightness (`Settings::local_exposure`)
//! post          ── bloom (soft knee, 13-tap down, tent up, energy-conserving) with the sun's shafts
//!                  through it, depth of field (stills), exposure, white balance, AgX tone mapping
//!                  with contrast (bright coloured light keeping its hue), the look (a print's
//!                  curve and colours; a 3D table at High), vignette, sRGB, grain, dither
//! sharpen       ── (temporal) what the resolve softened, contrast-adaptive
//! upscale       ── (under a render scale, not temporal) edge-adaptive upscale, then
//!                  contrast-adaptive sharpen
//! ```
//!
//! **What the lens does** (`post`): at `High` the eye adapts to the scene (exposure corrected
//! from a histogram metered on the GPU, within limits, over time; [`Lens::exposure`]), and the
//! grade's look is baked into a 3D table after AgX; with [`Settings::local_exposure`] the shade is
//! lifted and the sky held back by the light of what each pixel belongs to (a bilateral grid, so no
//! edge glows); bloom takes only the light above a soft knee
//! and puts it back spread; stills may have depth of field ([`Lens::focus`]). At `Fallback` the
//! grade's exposure is drawn as it is and the same look evaluated per pixel.
//!
//! **Render scale** ([`Settings::render_scale`]): the scene is drawn at a share of the output's
//! resolution (below it to save GPU time, above it to supersample) and brought to it by an
//! edge-adaptive upscale (after AMD's FSR 1 EASU) and a contrast-adaptive sharpen (after RCAS),
//! one pass each, or under temporal anti-aliasing by its resolve; the UI is drawn at the output's
//! own resolution.
//!
//! **What a frame cost** (`timing`): per pass, GPU time from timestamp queries where the adapter
//! has them ([`Renderer::gpu_timings`], read back a few frames later without stalling) and what
//! it drew ([`Renderer::frame_stats`]: logical draws, triangles, instances, lights).
//!
//! **Feedback** for what happens to the player, laid over the finished picture by the final
//! composite and animated by the game frame by frame: the impression of speed ([`Speed`]), a
//! tint engulfing the picture ([`Engulf`]), time slowed ([`Slow`]), blows landing
//! ([`ImpactPulse`]: a glow in a tint where one lands on screen, a ring rippling out from it that
//! bends the picture, colours split apart round it) and being struck from one side
//! ([`EdgePulse`]: the rim on that side darkening into a tint). In the scene, a struck model
//! flashes ([`ModelInstance::flash`]: its surface pushed towards a colour, most at its rim, a
//! darker core kept inside), and the camera may roll ([`Camera::up`]) for a jolt of the view.
//!
//! **Reading a figure, and what stands in front of it.** A model is lit by the scene alone, as
//! everything round it is: no light of its own along its silhouette, so it sits in the world
//! rather than outlined against it. A mesh instance may give way to the picture's subject
//! ([`MeshInstance::giving_way`]): within the frame's [`Clearing`] (a capsule from the eye to a
//! point the caller names) it dissolves most of the way through the ordered dither, in the
//! camera's view only, so a trunk between a third-person camera and its figure does not hide it.
//! And a guide may be drawn stark ([`Tint::stark`]: burnt into the ground, an ember line between
//! charred edges), which reads on ground of any colour and lightness. The caller says
//! which figures, which instances and which guides; the renderer knows none of their meanings.
//!
//! **Doing no more than the settings ask.** A renderer is built for its [`Settings`]
//! ([`Renderer::new`] on a [`Gpu`] opened first), and every optional feature they switch off
//! (shadows, the prepass, ambient occlusion and contact shadows, occlusion culling, probes,
//! the light and reflections on screen, the sky's environment map, temporal anti-aliasing, motion
//! blur, bloom and the sun's shafts, volumetrics, water's reflections, distortion, the
//! half-resolution soft sprites, hero shadows, the clouds, rain and snow with their shelter map,
//! strands, the upscale and sharpen, GPU timing, the tags image and the picture's layers) has no
//! pipeline, no target and no pass ([`Renderer::footprint`]), and those that change the shading
//! (the Flat path, the clouds, the sun's shadow maps and their soft edges, ambient occlusion, the
//! light on screen, the shelter map, the lens, the effects' detail) no code and no binding either:
//! each module is assembled for its [`Variant`], from only the WGSL that variant reaches
//! (`tier.rs`). A change of settings builds only the pipelines it changes
//! ([`PipelineBuild`]), reusing every shader module whose variant it keeps, and drops the ones no
//! longer used. Impostor bakes, decals (`High`) and the lens (`High`, while the eye adapts) hold
//! nothing until used.
//!
//! **Essential first.** A preview's renderer ([`Renderer::new_preview`]) builds the world's
//! passes in two steps ([`Renderer::prepare_world`]): first the essential ones, what the world's
//! first frame draws ([`Renderer::world_ready`] once they are in), then the rest (rain and snow,
//! particles, effects, guides, the water's trace: [`Renderer::world_whole`]), each drawn once its
//! pipeline is in. In a Chromium browser both are asked for as soon as the preview's own
//! pipelines are, so they compile while the preview draws (`startup`, *Compiled ahead*).
//!
//! **Doing no more than the frame asks.** Features a frame has switched off are left out of the
//! shaders rather than multiplied by zero (a clear sky without its cloud marcher, plain surfaces
//! without weather, shadow, AO or fog, a composite without the screen effects), each variant
//! pixel-identical to the general one. Uniform blocks are uploaded only where their bytes
//! changed. A frame of only retained meshes whose views, lighting and placements are unchanged
//! reuses the previous HDR image and only composites (and draws its UI).
//!
//! **Anti-aliasing** is 4× MSAA (geometry edges, cheap on every backend, WebGL2 included) with
//! the scene stored tone-mapped-reversibly so bright edges resolve cleanly, plus specular
//! anti-aliasing (roughness widened by normal variance) against sparkling highlights. At `High`
//! it may be temporal instead ([`Settings::temporal`], `temporal`): one jittered sample a pixel
//! drawn at the render scale and resolved at the output's size against a history reprojected by
//! depth, the camera and the skinned models' own motion, clipped to what the frame shows, with
//! the light that writes no depth (VFX, particles, guides) taken from the frame alone.
//! [`Renderer::render_image`] averages several sub-pixel-jittered frames either way, so stills
//! are sharp, smooth and deterministic. The sky's marched clouds (`clouds`, `High`) carry colour
//! history: behind everything and far away, they are reprojected by the camera's turn alone;
//! stills march them whole. Occlusion culling may also use previous depth to predict the initial
//! prepass, but retests against current depth and recovers exposed geometry in the same frame
//! (`cull`). Strand hair (`strands`) and hair cards (vertices flagged `HAIR` by `integra-model`) are
//! drawn with alpha to coverage, so they resolve with the MSAA samples and need no sorting
//! (without MSAA: a dithered alpha test); strands are solid where they are a third of a pixel
//! wide or more (partial strands under alpha to coverage share sample masks and never add up to
//! an opaque mass), partial only at their fine tips.
//! None of these steady what a shader decides per pixel: a count or a choice made there (boards
//! fitted to a face) comes from flat inputs, never interpolated ones (dress.wgsl `Face`), and
//! [`steady`] measures what flickers in any view as the camera moves by less than a pixel.
//!
//! **Backends and tiers**: natively Vulkan, Metal, DX12 or GL; in the browser WebGPU when the
//! browser offers an adapter, else WebGL2 through `integra-webgl`, the engine's own wgpu backend
//! straight over WebGL2 (wgpu's WebGL backend is not built: its tracking, validation and command
//! replay cost more CPU per frame than the renderer's own work). It draws the same pixels as
//! wgpu's GL backend; natively, `INTEGRA_BACKEND=webgl` puts headless renderers on it (over a
//! borrowed GL context), so the tests run on it too. What a frame may use is the renderer's
//! [`Tier`], decided from what the adapter can do: [`Tier::High`] is WebGPU's baseline (browser
//! WebGPU, and every native backend that meets it), where new rendering work goes and which may
//! use compute, storage buffers and indirect draws; [`Tier::Fallback`] is WebGL2's level, kept
//! working so every browser plays. Both tiers draw the same render-pass-only frame but for the
//! lens (`post`: the eye's adaptation and the look table are `High`'s) and the atmosphere's
//! lookup tables and volumetric light (`air.rs`; `atmosphere.rs` is the model both tiers light
//! from); techniques for `High` are added beside them (see `tier.rs` for how passes and shaders
//! diverge), and a native-only `Ultra` tier is planned for the native client. Float targets are
//! used where the adapter can render to them, else the scene falls back to 8-bit storage
//! without ambient occlusion and bloom.
//!
//! **Depth** is reversed (the near plane at 1, the far plane at 0) in a 32-bit float buffer, on
//! every tier: a float's precision, densest near zero, goes to what is far, so one camera sees a
//! face at arm's length and a ridge kilometres away without either fighting ([`Camera::far`] can
//! be kilometres). WebGL2 has no clip control, so its clip depth is remapped into GL's `-1..1`
//! and loses that gain; it is as precise there as a 24-bit buffer was. Pipelines name their depth
//! test by what passes (`DepthTest`: nearer, farther), never by a comparison, so nothing written
//! for one convention survives in the other. Shadow maps keep the standard convention
//! (orthographic: their depth is linear either way). No depth breaks a tie: two faces facing the
//! same way in one plane flicker whichever is drawn first, and the finer a float's precision,
//! the finer the flicker. What is drawn keeps its faces apart itself (a town's are settled as it
//! is dressed: `integra_settlement::draw::fights`).
//!
//! The renderer knows nothing about the simulation. Callers hand it a [`Frame`] (a camera, a
//! [`Lighting`] and flat lists of things to draw) and it draws them. Conventions: Y up,
//! right-handed, metres, linear RGB colours, column-major matrices.
//!
//! **Where the code is.** This file holds the [`Renderer`] itself (building it, changing its
//! settings, resizing); the rest by concern: `frame` (what a caller hands it each frame),
//! `settings`, `gpu` (the [`Gpu`] and the buffers, textures and uploads every pass shares),
//! `pipelines` (layouts, the pipeline cache and every pipeline), `targets`, `models` (uploading
//! models, meshes, impostors, decals, probes and ground cover), `keep` (what it was given, kept to
//! put on a new device after a lost one: [`Renderer::take_over`]), `prepare` (a frame's plan and its
//! uniforms) and `encode` (its passes recorded and presented or read back); each feature in its
//! own module beside them.

mod adapter;
use crate::adapter::prefer_software;
pub use crate::adapter::{AdapterPolicy, choose_adapter};
mod air;
mod atmosphere;
/// Indirect light baked on the CPU: surfaces' occlusion and sky, irradiance probes.
pub mod bake;
mod baked;
mod blades;
mod bound;
mod box_sets;
pub mod bursts;
mod carried;
mod clouds;
#[cfg(test)]
mod crowd;
mod cull;
mod decals;
mod distortion;
mod effects;
mod environment;
mod encode;
pub use encode::Reading;
#[cfg(test)]
mod feedback;
#[cfg(test)]
mod vfx_render;
#[cfg(test)]
mod volume_render;
mod fill;
mod frame;
mod frustum;
mod glance;
mod ground_cache;
mod gpu;
mod guides;
mod hair;
mod impostor;
mod indirect;
mod inset;
mod keep;
pub use crate::keep::KeptBytes;
pub use crate::inset::Inset;
mod snap;
pub use crate::snap::Snap;
mod layers;
mod lighting;
mod lights;
mod math;
mod memory;
pub use crate::memory::{GpuMemory, GpuPart, GpuUse};
mod mesh;
mod leaf_cards;
mod mipmaps;
mod models;
pub mod motion;
mod motion_blur;
pub mod shatter;
pub use crate::shatter::{Extent, Launch, Pose, Shattered, ShatteredId};
mod packed;
mod panorama;
mod particles;
mod placements;
pub use crate::placements::Placements;
mod pipelines;
mod post;
mod prepare;
mod readback;
#[cfg(test)]
mod regression;
mod scenery;
mod screen_light;
mod settings;
mod shared;
pub use crate::shared::{Shared, Tints};
mod shadow;
mod shadow_cache;
mod skinning;
mod soft_half;
pub use crate::soft_half::VfxResolution;
mod soft_order;
mod sort;
mod startup;
mod storm;
pub use startup::{Compile, hold_while};
pub mod steady;
mod static_mesh;
mod strands;
mod tags;
pub use crate::tags::{Coverage, TagImage, TagLayer};
mod targets;
mod temporal;
mod textures;
mod tier;
mod timing;
mod trails;
pub use crate::trails::{MAX_TRAILS, TrailArc, TrailBlade, TrailBody, TrailEdge, TrailErosion, TrailFrame, TrailPoint, TrailSpec, Trails};
mod ui;
mod uploads;
mod vfx;
mod vfx_body;
mod balance;
pub use crate::balance::{Accent, Balance, EffectLight, FigureLight, HITS, Hit, SkinPlace};
mod vfx_emit;
mod vfx_mesh;
pub mod vfx_sim;
mod vfx_slots;
mod view_cone;
mod volume;
pub use crate::volume::{LEAST_STEPS as LEAST_VOLUME_STEPS, MAX_VOLUMES, NOISE_SIDE as VOLUME_NOISE_SIDE, VolumeDetail, noise as volume_noise};
mod visibility;
mod water;
mod weather;
mod weathering;

pub use crate::frame::*;
pub use crate::frustum::{Frustum, Spheres};
pub use crate::gpu::*;
pub use crate::models::*;
pub use crate::pipelines::*;
use crate::prepare::*;
pub use crate::settings::*;
use crate::targets::*;

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use integra_math::vec::normalize_or_zero;
use integra_model::Baked;
use integra_model::bake::Vertex as ModelVertex;
use integra_model::recipe::{MAX_BONES, MAX_DECALS, MAX_MATERIALS};
pub use integra_model::tiers::BlockFormat;

pub use crate::air::{FULL_SLICES, FULL_TILE, HALF_SLICES, HALF_TILE, MAX_FOG, Volumetrics};
pub use crate::atmosphere::{Air, Atmosphere, Bearing, Daytime, Outdoors};
pub use crate::blades::{Blade, Blades, BladesId};
pub use crate::box_sets::BoxSetId;
pub use crate::cull::CullStats;
pub use crate::decals::{Decal, DecalKind, DecalsId, MAX_DRAWN as MAX_DECALS_DRAWN};
pub use crate::effects::{BURNS_SIZE, Burns, Cover, EffectParticle, EffectSprite, Effects, Patch, Surfaces, Veil};
pub use crate::fill::{FillStats, fit_effects, fit_particles};
pub use crate::vfx::{
    FogBlob, MAX_BOOKS as MAX_VFX_BOOKS, MAX_MATERIALS as MAX_VFX_MATERIALS, RAMP_WIDTH as VFX_RAMP_WIDTH, RibbonPoint,
    Vfx, VfxBook, VfxLayer, VfxLayers, VfxLibrary, VfxMaterial, VfxMesh, VfxRibbon, VfxShape, VfxSprite, VfxVolume, VfxVolumeShape, ramp as vfx_ramp,
};
pub use crate::vfx_sim::{VfxSimEvent, VfxSimFrame, VfxSimLayer, VfxSimLook, VfxSimParticle};
pub use crate::vfx_emit::{CHUNK as VFX_CHUNK, MAX_EMITTED as MAX_VFX_EMITTED, ROW as VFX_ROW, VfxEmitter, VfxRow, curled as vfx_curled, emit_hash};
pub use crate::vfx_body::{BodySurface, PosedBody};
pub use crate::vfx_mesh::{VfxDebris, VfxPieces};
pub use crate::guides::{
    Drape, Edge, Flow, Glyph, Ground, GuideMesh, GuideVertex, Guides, Look, Mark, MarkSpec, MarkView, Meaning, Ring, Tint,
};
pub use crate::impostor::{IMPOSTOR_BYTES, IMPOSTOR_FRAME_TEXELS, IMPOSTOR_FRAMES, IMPOSTOR_LEVELS, ImpostorStats};
pub use crate::indirect::{
    Probe, ProbeSet, ProbeStats, ProbesId, RAYS as PROBE_RAYS, SKY as PROBE_SKY, SPACING as PROBE_SPACING,
    SUN_BINS as PROBE_SUN_BINS, Surfel, Walls as ProbeWalls, ray_directions as probe_ray_directions,
    sun_bins as probe_sun_bins,
};
pub use crate::lighting::{Clouds, Deck, DirectionalLight, Fog, Glow, Grade, Lighting, STORM_GLOWS, Sky, Storm};
pub use crate::lights::{
    CLUSTER_INDICES, CLUSTER_LIGHTS, CLUSTERS, ClusterStats, Cone, FALLBACK_LIGHTS, GpuLight, HERO_SHADOWS, Lamp,
    LampShape, LightGrid, MAX_CLUSTERED, PointLight, flicker, list_bytes as light_list_bytes, waver,
};
pub use crate::math::Mat4;
use crate::math::Vec3;
use crate::mesh::{MeshData, Vertex};
pub use crate::particles::{Particle, Sprite, back_to_front};
pub use crate::post::{Exposure, Focus, Lens};
use crate::static_mesh::StaticMeshes;
pub use crate::static_mesh::{
    Built, BuiltVertex, LOD_BAND, Level, Lods, MAX_LEVELS, MeshBatch, MeshId, MeshInstance, MeshInstancesId,
    MeshVertex, SWAY_MARGIN, Shading, SurfaceMapsId, with_blade_partners,
};
pub use crate::scenery::scan_levels;
pub use crate::tier::{Tier, Variant, shaders};
pub use crate::glance::Glance;
pub use crate::ground_cache::{Land, LandId, LandSample};
pub use crate::timing::{CpuTimings, FrameStats, GpuTimings, PassStats, PassTime};
pub use crate::view_cone::ViewCone;
pub use crate::visibility::{
    Buckets, CLUSTER_SIZE, InstanceSet, MAX_DIRECT_RANGES, MAX_RUNS, MAX_VIEWS, MeshView, ViewCull, ViewPlan,
    instance_sphere, view_ranges,
};
use crate::visibility::{ShapeInstances, transform_sphere};
pub use crate::water::{Reflections, WaterOptics};
pub use crate::weathering::{MAX_WEATHERINGS, WeatheringId};
pub use integra_surface::{Pattern, Rgb, Weathering, WeatheringPatch};

/// Vec4s per material in a model draw's uniform (see `model.wgsl`).
const MATERIAL_VEC4S: usize = 4;

/// The most a tint scales a texture or a groom by, per channel (black hair tinted white is
/// noise, not hair).
pub const MAX_RECOLOR: f32 = 64.0;

/// Re-exported so callers build a [`wgpu::SurfaceTarget`] against the same wgpu version.
pub use wgpu;

#[derive(Debug)]
pub enum RenderError {
    /// The canvas or window could not be turned into a drawing surface.
    Surface(String),
    /// No GPU adapter can draw to the surface (on the web: neither WebGPU nor WebGL2).
    Adapter(String),
    Device(String),
    /// The surface is gone for good; build a new [`Renderer`] on a new target.
    SurfaceLost,
    /// The GPU device was lost (a driver reset, the browser reclaiming it: WebGPU's counterpart
    /// of a lost WebGL context); build a new [`Renderer`], on the same target if it still exists.
    DeviceLost,
    /// The GPU reported a validation error while acquiring the frame.
    Validation,
    /// Reading the image back from the GPU failed.
    Readback(String),
    /// The call needs a different kind of renderer (an image renderer, or a surface renderer).
    WrongTarget,
    /// The call reads what a setting keeps, and that setting is off: the [`Settings`] field
    /// named (`tags`: [`Renderer::read_tags`]; `layers`: [`Renderer::read_world`]).
    Off(&'static str),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Surface(why) => write!(f, "cannot create a drawing surface: {why}"),
            RenderError::Adapter(why) => write!(f, "no usable GPU adapter: {why}"),
            RenderError::Device(why) => write!(f, "cannot open the GPU device: {why}"),
            RenderError::SurfaceLost => write!(f, "the drawing surface was lost"),
            RenderError::DeviceLost => write!(f, "the GPU device was lost"),
            RenderError::Validation => write!(f, "GPU validation error while acquiring a frame"),
            RenderError::Readback(why) => write!(f, "cannot read the image back: {why}"),
            RenderError::WrongTarget => write!(f, "this renderer draws to a different kind of target"),
            RenderError::Off(setting) => write!(f, "`Settings::{setting}` is off: nothing keeps what this reads"),
        }
    }
}

impl std::error::Error for RenderError {}

// ---- constants ------------------------------------------------------------------------------

/// Ink line width at 1080 lines; scaled with the target's height.
const OUTLINE_PX_AT_1080: f32 = 2.2;
/// The scene's depth: reversed, float (the crate documentation's *Depth*).
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// What the scene's depth is cleared to: the far plane, reversed.
const DEPTH_CLEAR: f32 = 0.0;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const FLOAT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The pictures a render scale goes through ([`Scaled`]): display-encoded in the shader.
const SCALED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The render scale's bounds.
const RENDER_SCALE: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// How far contact shadows march towards the sun, metres: what the shadow maps' texels are too
/// coarse for.
const CONTACT_LENGTH: f32 = 0.6;
/// The tangent of the sun's radius as soft shadows see it (`Settings::soft_shadows`): a haze's,
/// wider than the bare disc's 0.0047, so a roof's shadow is soft at its edge and a railing's sharp.
const SUN_TANGENT: f32 = 0.012;
/// The view depths contact shadows fade out between, metres (beyond, the shadow maps' texels are
/// as fine as what they would add).
const CONTACT_FADE: [f32; 2] = [25.0, 45.0];
/// How thick a depth sample is taken to be by contact shadows, metres: what is further behind
/// it casts nothing.
const CONTACT_THICKNESS: f32 = 0.35;
/// How far the sun's shadows reach unless the settings say otherwise, metres.
const DEFAULT_SHADOW_DISTANCE: f32 = 150.0;
/// The view distance out to which shadows of what sways in the wind sway too, metres: a cascade
/// whose slice begins beyond it draws them as they stand, so the shadow cache keeps them
/// (`prepare.rs`).
const SWAY_SHADOWS: f32 = 20.0;
/// The shortest shadow reach settings may ask for, metres.
const MIN_SHADOW_DISTANCE: f32 = 4.0;
/// How strongly a scaled picture is sharpened unless the settings say otherwise.
const DEFAULT_SHARPEN: f32 = 0.5;
/// How far local lights reach unless the settings say otherwise, metres.
const DEFAULT_LAMP_DISTANCE: f32 = 120.0;
/// The screens' worth of weighted soft sprites a frame blends unless the settings say otherwise
/// ([`Settings::fill`]).
const DEFAULT_FILL: f32 = 24.0;
/// The smallest cap settings may put on a model texture's side, texels.
const MIN_TEXTURE_SIZE: u32 = 64;
/// Below this share of strands drawn ([`Settings::strands`]) they cast no shadow.
pub const STRAND_SHADOW_SHARE: f32 = 0.5;

/// The size a scene of output `size` is drawn at under `scale`.
fn render_size(size: (u32, u32), scale: f32, max_dimension: u32) -> (u32, u32) {
    let side = |n: u32| ((n as f32 * scale).round() as u32).clamp(1, max_dimension);
    if scale == 1.0 { size } else { (side(size.0), side(size.1)) }
}
/// Bytes per view slot (main camera, then one per shadow cascade).
const VIEW_STRIDE: u64 = 256;
const VIEW_SLOTS: u64 = 7 + HERO_SHADOWS as u64;
/// The view slot of the shelter map (`weather`), after the main camera's and the cascades'.
const SHELTER_SLOT: usize = 5;
/// The view slot of the first hero shadow (lights.rs), after the shelter map's.
const HERO_SLOT: usize = 6;
/// The view slot of the soft sprites drawn at half resolution (`soft_half`): the main camera's,
/// its viewport half the scene's. After the hero shadows'.
const HALF_SLOT: usize = HERO_SLOT + HERO_SHADOWS;
/// Bytes per model draw in the per-draw uniform buffer (a multiple of the 256-byte alignment).
const DRAW_STRIDE: u64 = (size_of::<DrawUniform>() as u64).div_ceil(256) * 256;
const BLOOM_LEVELS: usize = 6;
/// The prepass clears its view depth to this, metres: "nothing here" for ambient occlusion (past
/// any far plane a camera is given, and within a half float's range).
const FAR_DEPTH: f64 = 6.0e4;

// ---- uniforms (laid out to match the WGSL) ----------------------------------------------------

// ---- GPU resources --------------------------------------------------------------------------

/// Tells renderers apart, for [`PipelineSet`]s (a client may build a new renderer while one
/// builds pipelines for the old).
static NEXT_RENDERER: AtomicU64 = AtomicU64::new(1);

// ---- renderer -------------------------------------------------------------------------------

/// What a renderer holds for its settings ([`Renderer::footprint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    /// Built render pipelines in the scene and post caches, including the shadow cache.
    /// Excludes deferred recipes and separate helpers such as UI and compute.
    pub pipelines: usize,
    pub shader_modules: usize,
    /// The WGSL those modules are assembled from, bytes: what the browser parses and compiles.
    pub shader_bytes: usize,
    /// Resources bound by the scene's group 0 (view and lighting) and, while the lens is held,
    /// the composite's group 1: a feature off binds nothing.
    pub bindings: usize,
    /// Textures sized to the output (the scene's targets and every feature's), the sun's shadow
    /// atlas, the shelter map and the probe volume, and their bytes.
    pub targets: usize,
    pub target_bytes: u64,
}

pub struct Renderer {
    output: Output,
    /// What the GPU was opened from and on: an inset's canvas is made a surface of the same
    /// device with them ([`Renderer::inset`]).
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    /// The picture drawn is an inset's ([`Inset`]): transparent where nothing is drawn, no sky.
    transparent: bool,
    /// What the HDR image (and its bloom) on the targets shows, while it can be reused, and how many
    /// frames of it were drawn ([`Renderer::keeps`]).
    scene_key: Option<(SceneKey, u32)>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Frames actually submitted (an occluded or unavailable surface does not count).
    submitted_frames: u64,
    /// Set by the device's lost callback (which may run on another thread).
    lost: Arc<AtomicBool>,
    /// GPU errors nobody caught, once [`Renderer::capture_errors`] asked for them.
    errors: Arc<Mutex<GpuErrors>>,
    backend: wgpu::Backend,
    adapter_name: String,
    /// The surface's format (or the image's).
    format: wgpu::TextureFormat,
    /// The surface's sRGB view, where its own format is not sRGB ([`Gpu`]'s): the Flat path's
    /// output.
    srgb_view: Option<wgpu::TextureFormat>,
    caps: Capabilities,
    /// [`NEXT_RENDERER`]'s number for this one.
    id: u64,
    /// The settings drawn with. `msaa` is the multisampling `pipelines` are built for, which
    /// lags `wanted_msaa` while a [`PipelineBuild`] for it runs; a feature switched on draws
    /// once its pipelines are installed.
    settings: Settings,
    wanted_msaa: bool,
    /// The Flat path asked for: like `msaa`, drawn once its pipelines are installed.
    wanted_flat: bool,
    /// Whether the world's passes are asked for ([`Renderer::prepare_world`]).
    world: bool,
    /// What a [`PipelineBuild`] handed out is building for, until it is installed.
    building: Option<Want>,
    /// Whether a layered mesh was uploaded ([`Renderer::upload_layered_mesh`]): from then on the
    /// world's passes hold the layered pipelines (`Want::layered`, `scenery.rs`).
    layered: bool,
    /// In a browser, the build of the layered pipelines the renderer runs itself
    /// (`Renderer::build_layered`), once it is done: installed with the next frame.
    #[cfg(target_arch = "wasm32")]
    layered_build: std::rc::Rc<std::cell::RefCell<Option<PipelineSet>>>,
    /// The smaller shelter map (WebGL2 in a browser).
    lean_shelter: bool,
    width: u32,
    height: u32,
    max_dimension: u32,
    layouts: Layouts,
    pipelines: Pipelines,
    pipeline_cache: Option<wgpu::PipelineCache>,
    view_buffer: UniformBuffer,
    scene_buffer: UniformBuffer,
    post_buffer: UniformBuffer,
    /// Every weathering drawn with ([`Renderer::weathering`]), and its GPU copy.
    weatherings: weathering::Table,
    weathering_buffer: UniformBuffer,
    /// The decals placed ([`Renderer::add_decals`]), and at `High` the GPU's copy of those drawn.
    decals: decals::Decals,
    decal_buffer: Option<UniformBuffer>,
    /// The irradiance probes placed ([`Renderer::add_probes`]), and at `High` their volume.
    indirect: indirect::Indirect,
    /// The frame's local lights, their clusters and hero shadows (lights.rs).
    local: lights::Local,
    /// How light that is not the scene's own is held against it (balance.rs).
    balance: Balance,
    view_a: wgpu::BindGroup,
    /// The noise lattice and the leaf cards' shapes (baked.rs).
    baked: baked::Baked,
    /// What was baked of the map's ground, at `High` (ground_cache.rs).
    ground_cache: Option<ground_cache::GroundCache>,
    shadow_atlas: Tex,
    /// What static casters wrote into the shadow maps (`Settings::shadow_cache`).
    shadow_cache: Option<shadow_cache::ShadowCache>,
    /// The cascades last drawn with, held while they can be (`Settings::shadow_stagger`).
    held_cascades: shadow::Held,
    /// The projections of the last frame's cascades: one that stayed put may be kept.
    last_cascades: Vec<Mat4>,
    /// Draw every cascade whole, whatever of it is looked up.
    #[cfg(test)]
    pub(crate) whole_cascades: bool,
    /// Compute skinning (`High`, `Settings::compute_skinning`).
    skin: Option<skinning::ComputeSkin>,
    /// Temporal anti-aliasing's pipelines (`High`, `Settings::temporal`), and the models drawn a
    /// frame before, whose motion it draws (`temporal`).
    temporal: Option<temporal::TemporalGpu>,
    moved: temporal::Moved,
    /// What gathers the light on screen and keeps the picture it is read from (`High`,
    /// `Settings::bounce`, `Settings::surface_reflections`), and motion blur's pipelines
    /// (`Settings::motion_blur`).
    screen: Option<screen_light::ScreenLight>,
    blur: Option<motion_blur::MotionBlur>,
    /// What is overhead, seen from above (`weather`): a depth map [`Renderer::shelter_size`]
    /// texels a side.
    shelter: Tex,
    shelter_size: u32,
    /// Whether a frame's weather has needed the shelter map yet: it is a single texel until then
    /// (`targets::shelter_size`), so a renderer that never sees rain or snow never holds it.
    sheltered: bool,
    /// Where the grass is burnt ([`Burns`]): two channels, [`BURNS_SIZE`] square.
    burns: Tex,
    shadow_sampler: wgpu::Sampler,
    linear_sampler: wgpu::Sampler,
    atlas_sampler: wgpu::Sampler,
    surface_sampler: wgpu::Sampler,
    /// 1×1 stand-ins for models without textures: white, flat normal; and the decal atlas of
    /// every model without decals (transparent).
    white: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    no_decals: wgpu::TextureView,
    targets: Targets,
    draws: DrawBuffer,
    cube: Mesh,
    sphere: Mesh,
    box_instances: ShapeInstances,
    sphere_instances: ShapeInstances,
    /// The frame's panes of glass ([`Instance::glass`]), apart from its opaque boxes: drawn in
    /// the camera's glass pass only. The frame's boxes split between them (`prepare.rs`) where
    /// any is glass.
    glass_instances: ShapeInstances,
    opaque_boxes: Vec<Instance>,
    glass_boxes: Vec<Instance>,
    /// Retained box sets (`box_sets`), and those the frame draws.
    box_sets: box_sets::BoxSets,
    /// Reused CPU staging for model uniforms, populated only for visible models.
    draw_bytes: Vec<u8>,
    sky_harmonics: lighting::SkyHarmonics,
    /// How far the wind has carried what drifts on it, over the live frames.
    carried: carried::Carried,
    /// The atmosphere's tables (`High` only).
    air: Option<air::AirTables>,
    /// The water's depth pyramid and what every frame's water shares (`High` with float
    /// targets).
    water: Option<water::WaterPasses>,
    guides: guides::GuideBuffers,
    particles: particles::ParticleBuffer,
    effects: effects::EffectBuffers,
    /// Every kind of soft sprite in one back-to-front order (`soft_order.rs`).
    soft_order: soft_order::SoftOrder,
    /// The VFX library and this frame's VFX (`vfx.rs`).
    vfx: vfx::VfxBuffers,
    /// This frame's volumes and the noise they read (`volume.rs`).
    volumes: volume::VolumeBuffers,
    /// This frame's trails (`trails.rs`).
    trails: trails::TrailBuffers,
    meshes: StaticMeshes,
    /// Shattered meshes and this frame's shattered objects (`shatter.rs`).
    shatters: shatter::gpu::Shatters,
    /// Impostors' atlases and their bakes (`High`).
    impostors: Option<impostor::Impostors>,
    mipmaps: mipmaps::Mipmaps,
    blades: blades::BladeFields,
    /// By [`ModelId`]; none once released (ids are not reused).
    models: Vec<Option<GpuModel>>,
    /// By [`ModelId`], what each model is made again from on a new device (`keep.rs`): none for
    /// one uploaded prepared (not kept) and once released.
    kept_models: Vec<Option<models::ModelSource<'static>>>,
    /// How many times what it holds was put on a new device ([`Renderer::restores`]).
    restores: u32,
    /// Impostors to bake again after a lost device, once the world's passes are in (`keep.rs`).
    rebake: Vec<MeshId>,
    cloth: ClothBuffers,
    /// Per draw slot this frame: the share of its strands drawn in view and into shadows.
    strand_shares: Vec<[f32; 2]>,
    ui: ui::UiLayer,
    /// `High`: the eye's adaptation and the look table (`post`).
    lens: Option<post::LensGpu>,
    /// GPU time and stats per pass (`timing`).
    profiler: timing::Profiler,
    /// A glance at each frame's picture, once asked for ([`Renderer::glances`]).
    glancer: Option<glance::Glancer>,
    /// Small pictures of frames, once asked for ([`Renderer::snap`]).
    snapper: Option<snap::Snapper>,
    /// What its own build compiled ahead, timed, until taken ([`Renderer::take_compiles`]).
    compiles: Vec<startup::Compile>,
    /// What pipelines are compiled ahead on (`startup`), where that pays.
    ahead: Option<startup::Shared>,
    /// With the world's passes, whether all of them are asked for or only the essential ones
    /// ([`Renderer::prepare_world`]).
    whole: bool,
}

impl Renderer {
    /// Prepare a full world at the adapter's supported settings. Each pipeline
    /// compiles once, when a draw first needs it. For interactive loading screens
    /// see [Self::new_preview], [Self::new_prewarmed] or [Self::prewarm_mesh_shadings].
    pub async fn new(gpu: Gpu, settings: Settings) -> Renderer {
        Renderer::build(gpu, settings, true, false).await
    }

    /// Compile the world's render and VFX pipelines before handing the renderer
    /// back. Use this when a first-use pause during play would be more expensive
    /// than waiting at startup. Also warms the standard helper passes.
    pub async fn new_prewarmed(gpu: Gpu, settings: Settings) -> Renderer {
        Renderer::build(gpu, settings, true, true).await
    }

    /// A character-preview renderer. World shaders are prepared by `prepare_world` while
    /// the preview keeps drawing; the device and character pipelines are reused.
    pub async fn new_preview(gpu: Gpu, settings: Settings) -> Renderer {
        Renderer::build(gpu, settings, false, true).await
    }

    /// An image renderer ([`Gpu::headless`]) at `settings`, the world's passes included. For tools
    /// and tests; see [`Gpu::headless`] for the adapter it opens.
    pub async fn headless(width: u32, height: u32, settings: Settings) -> Result<Renderer, RenderError> {
        Ok(Renderer::new(Gpu::headless(width, height).await?, settings).await)
    }

    async fn build(gpu: Gpu, settings: Settings, world: bool, prewarm: bool) -> Renderer {
        let Gpu {
            instance,
            adapter: owned_adapter,
            device,
            queue,
            pipeline_cache,
            max_dimension,
            format,
            srgb_view,
            output,
        } = gpu;
        let adapter = &owned_adapter;
        let (width, height) = match &output {
            Output::Surface { config, .. } => (config.width, config.height),
            Output::Image { texture } => (texture.width(), texture.height()),
        };
        let float_features = adapter.get_texture_format_features(FLOAT_FORMAT);
        let float = float_features.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            && float_features.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE);
        let hdr = if float { FLOAT_FORMAT } else { wgpu::TextureFormat::Rgba8Unorm };
        let hdr_features = adapter.get_texture_format_features(hdr).flags;
        let msaa4 = hdr_features.sample_count_supported(4)
            && hdr_features.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
            && adapter.get_texture_format_features(DEPTH_FORMAT).flags.sample_count_supported(4);
        let tier = Tier::of(adapter);
        let caps = Capabilities { tier, hdr, float, msaa4 };
        let info = adapter.get_info();
        // WebGL2 in a browser gets the smaller shelter map.
        let lean = cfg!(target_arch = "wasm32") && tier == Tier::Fallback;
        let settings = settings.clamped(caps, max_dimension);
        let anisotropic =
            adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING);
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        device.set_device_lost_callback(move |reason, _| {
            // `Destroyed` is this renderer going away on purpose, not a loss.
            if reason == wgpu::DeviceLostReason::Unknown {
                flag.store(true, Ordering::Relaxed);
            }
        });

        let layouts = create_layouts(&device, tier);
        let air = (tier >= Tier::High)
            .then(|| air::AirTables::new(&device, &queue, pipeline_cache.clone(), settings.environment));
        let water = (tier >= Tier::High && float).then(|| water::WaterPasses::new(&device, pipeline_cache.clone()));
        let image = matches!(output, Output::Image { .. });
        let output_format = if settings.flat { srgb_view.unwrap_or(format) } else { format };
        let ahead = prewarm.then(|| startup::Ahead::new(&device)).flatten();
        let (pipelines, compiles) = startup::compiled_ahead(
            ahead.as_deref(),
            async |pass| {
                create_pipelines(
                    &device,
                    &layouts,
                    caps,
                    settings.want(world, image),
                    output_format,
                    None,
                    pass,
                    prewarm,
                    pipeline_cache.as_ref(),
                )
                .await
            },
            // A preview's renderer asks for the world's passes next, the essential ones first
            // (`Renderer::prepare_world`): they compile while the preview draws.
            || {
                if let (false, Some(ahead)) = (world, &ahead) {
                    let world = settings.want(true, image);
                    pipelines::ask_ahead(
                        ahead.clone(),
                        device.clone(),
                        layouts.clone(),
                        caps,
                        vec![Want { whole: false, ..world }, world],
                        output_format,
                    );
                }
            },
        )
        .await;
        let view_buffer = UniformBuffer::new(&device, "views", VIEW_STRIDE * VIEW_SLOTS);
        let scene_buffer = UniformBuffer::new(&device, "scene", size_of::<SceneUniform>() as u64);
        let post_buffer = UniformBuffer::new(&device, "post", size_of::<PostUniform>() as u64);
        let weathering_buffer = UniformBuffer::new(&device, "weathering", weathering::TABLE_BYTES);
        let decal_buffer =
            (tier >= Tier::High).then(|| UniformBuffer::new(&device, "decals", decals::BLOCK_BYTES));
        let indirect = indirect::Indirect::new(&device, tier >= Tier::High, settings.probes);
        let local = lights::Local::new(&device, tier >= Tier::High, settings.hero_shadows > 0);
        let baked = baked::Baked::new(&device, &queue, tier, prewarm);
        let ground_cache = layouts.land.as_ref().map(|layout| ground_cache::GroundCache::new(&device, layout));
        let view_a = baked.depth_group(&device, &layouts.view_a, &view_buffer, &scene_buffer);
        let linear = |address: wgpu::AddressMode, aniso: u16| wgpu::SamplerDescriptor {
            address_mode_u: address,
            address_mode_v: address,
            address_mode_w: address,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: aniso,
            ..Default::default()
        };
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..linear(wgpu::AddressMode::ClampToEdge, 1)
        });
        // Post-processing reads only single-level targets, where the mipmap filter changes no
        // pixel. It is bilinear all the same: on Chrome's software WebGL (ANGLE on SwiftShader,
        // what a browser falls back to without a usable GPU) trilinear sampling of a half-float
        // target cost ~0.4 ms more per full-screen pass at 480×360.
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..linear(wgpu::AddressMode::ClampToEdge, 1)
        });
        let atlas_sampler = device.create_sampler(&linear(wgpu::AddressMode::ClampToEdge, 1));
        let surface_sampler =
            device.create_sampler(&linear(wgpu::AddressMode::Repeat, if anisotropic { 8 } else { 1 }));
        let white = solid_texture(&device, &queue, [255, 255, 255, 255], wgpu::TextureFormat::Rgba8UnormSrgb);
        let flat_normal = solid_texture(&device, &queue, [128, 128, 255, 255], wgpu::TextureFormat::Rgba8Unorm);
        let no_decals = solid_texture(&device, &queue, [0; 4], wgpu::TextureFormat::Rgba8UnormSrgb);
        let shadow_atlas = create_shadow_atlas(&device, shadow_atlas_tile(&settings));
        let shelter_size = shelter_size(&settings, lean, max_dimension, false);
        let shelter = Tex::new(&device, "shelter", (shelter_size, shelter_size), SHADOW_FORMAT, 1);
        let burns = create_burns(&device);
        let temporal = settings.temporal.then(|| temporal::TemporalGpu::new(&device, pipeline_cache.clone()));
        let screen =
            settings.screen_light().then(|| screen_light::ScreenLight::new(&device, pipeline_cache.clone()));
        let blur =
            (settings.motion_blur > 0.0).then(|| motion_blur::MotionBlur::new(&device, pipeline_cache.clone()));
        let targets = create_targets(
            &device,
            &layouts,
            caps,
            &settings,
            render_size((width, height), settings.render_scale, max_dimension),
            matches!(output, Output::Image { .. }),
            TargetInputs {
                output: (width, height),
                view_buffer: &view_buffer,
                scene_buffer: &scene_buffer,
                post_buffer: &post_buffer,
                shadow: &shadow_atlas.view,
                shadow_sampler: &shadow_sampler,
                linear_sampler: &linear_sampler,
                baked: &baked,
                burns: &burns.view,
                shelter: &shelter.view,
                air: air.as_ref(),
                weathering: &weathering_buffer,
                decals: decal_buffer.as_deref(),
                indirect: indirect.gpu.as_ref(),
                lights: local.gpu.as_ref(),
                water: water.as_ref(),
                temporal: temporal.as_ref(),
                screen: screen.as_ref(),
                blur: blur.as_ref(),
                scene_format: scene_format(settings.flat, output_format, caps.hdr),
                view_b: (&pipelines.view_b, pipelines.want.variant(tier)),
            },
        );
        let draws = DrawBuffer::new(&device, &layouts.draw, 16);
        // The lens's resources while the post module's variant reads them (`High`, the eye adapting).
        let mut lens = layouts
            .lens
            .as_ref()
            .filter(|_| pipelines.post_module.variant.lens)
            .map(|layout| post::LensGpu::new(&device, &queue, layout, pipeline_cache.clone(), settings.local_exposure));
        if let Some(lens) = &mut lens {
            lens.bind(&device, &targets.metered());
        }
        let profiler = timing::Profiler::new(&device, &queue, tier, settings.gpu_timing);
        let skin = settings.compute_skinning.then(|| skinning::ComputeSkin::new(&device, pipeline_cache.clone()));
        let shadow_cache = settings.shadow_cache.then(|| {
            shadow_cache::ShadowCache::new(
                &device,
                tier,
                shadow_atlas_tile(&settings),
                SHADOW_FORMAT,
                pipeline_cache.clone(),
            )
        });

        let renderer = Renderer {
            compiles,
            ahead,
            whole: true,
            lens,
            profiler,
            glancer: None,
            snapper: None,
            scene_key: None,
            ui: ui::UiLayer::new(&device, tier, format, pipeline_cache.clone()),
            cube: Mesh::upload(&device, &queue, "cube", &mesh::cube()),
            sphere: Mesh::upload(&device, &queue, "sphere", &mesh::sphere(16, 28)),
            box_instances: ShapeInstances::new(&device, "box instances", false),
            sphere_instances: ShapeInstances::new(&device, "sphere instances", true),
            glass_instances: ShapeInstances::new(&device, "glass instances", false),
            opaque_boxes: Vec::new(),
            glass_boxes: Vec::new(),
            box_sets: box_sets::BoxSets::default(),
            draw_bytes: Vec::new(),
            sky_harmonics: lighting::SkyHarmonics::default(),
            carried: carried::Carried::default(),
            air,
            water,
            guides: guides::GuideBuffers::new(&device),
            particles: particles::ParticleBuffer::new(&device),
            effects: effects::EffectBuffers::new(&device),
            soft_order: soft_order::SoftOrder::default(),
            vfx: vfx::VfxBuffers::new(&device, &queue, layouts.vfx.clone()),
            volumes: volume::VolumeBuffers::default(),
            trails: trails::TrailBuffers::new(&device, &layouts.trails),
            meshes: StaticMeshes::new(&device, tier, settings.packed_vertices, pipeline_cache.clone()),
            shatters: shatter::gpu::Shatters::new(&device, settings.packed_vertices),
            impostors: None,
            mipmaps: mipmaps::Mipmaps::new(&device, tier, pipeline_cache.clone()),
            blades: blades::BladeFields::new(&device, &layouts.blades),
            adapter_name: format!("{} ({:?})", info.name, info.backend),
            backend: info.backend,
            instance,
            adapter: owned_adapter.clone(),
            transparent: false,
            output,
            device,
            queue,
            pipeline_cache,
            submitted_frames: 0,
            lost,
            errors: Arc::new(Mutex::new(GpuErrors::default())),
            format,
            srgb_view,
            caps,
            id: NEXT_RENDERER.fetch_add(1, Ordering::Relaxed),
            settings,
            wanted_msaa: settings.msaa,
            wanted_flat: settings.flat,
            world,
            lean_shelter: lean,
            building: None,
            layered: false,
            #[cfg(target_arch = "wasm32")]
            layered_build: Default::default(),
            width,
            height,
            max_dimension,
            layouts,
            pipelines,
            view_buffer,
            scene_buffer,
            post_buffer,
            weatherings: weathering::Table::new(),
            weathering_buffer,
            decals: decals::Decals::new(),
            decal_buffer,
            indirect,
            local,
            balance: Balance::default(),
            view_a,
            baked,
            ground_cache,
            shadow_cache,
            held_cascades: shadow::Held::default(),
            last_cascades: Vec::new(),
            #[cfg(test)]
            whole_cascades: false,
            skin,
            temporal,
            screen,
            blur,
            moved: temporal::Moved::default(),
            shadow_atlas,
            shelter,
            shelter_size,
            sheltered: false,
            burns,
            shadow_sampler,
            linear_sampler,
            atlas_sampler,
            surface_sampler,
            white,
            flat_normal,
            no_decals,
            targets,
            draws,
            models: Vec::new(),
            kept_models: Vec::new(),
            restores: 0,
            rebake: Vec::new(),
            cloth: ClothBuffers::default(),
            strand_shares: Vec::new(),
        };
        // These helpers live outside the world pipeline cache. Preserve preview's
        // existing loading work so its first use in play cannot stall on a compile.
        if prewarm {
            startup::step(|| renderer.ui.pipeline(&renderer.device)).await;
            startup::step(|| renderer.mipmaps.surface_pipeline(&renderer.device)).await;
            if let Some(skin) = &renderer.skin {
                startup::step(|| skin.pipeline()).await;
            }
            if let Some(culling) = &renderer.meshes.culling {
                startup::step(|| culling.prewarm()).await;
            }
            if let Some(air) = &renderer.air {
                startup::step(|| air.prewarm()).await;
            }
            if let Some(screen) = &renderer.screen {
                startup::step(|| screen.prewarm(settings.bounce != ScreenDetail::Off)).await;
            }
            if let Some(blur) = &renderer.blur {
                startup::step(|| blur.pipelines()).await;
            }
            if let Some(lens) = &renderer.lens {
                startup::step(|| lens.prewarm()).await;
            }
            if let Some(cache) = &renderer.shadow_cache {
                startup::step(|| cache.prewarm()).await;
            }
            if let Some(water) = &renderer.water {
                startup::step(|| water.depth_pipelines(settings.msaa && caps.msaa4)).await;
            }
        }
        renderer
    }

    /// Keep the GPU's uncaught errors (a shader the driver refuses, an invalid pipeline or
    /// draw) for [`Renderer::take_errors`] instead of what wgpu does by default: natively it
    /// panics, and in a browser nobody hears of it (WebGPU refuses every frame that uses the bad
    /// object, and the canvas just goes black). A client calls this so it can say so.
    pub fn capture_errors(&self) {
        let errors = self.errors.clone();
        self.device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            if let Ok(mut errors) = errors.lock() {
                errors.push(error.to_string());
            }
        }));
    }

    /// The uncaught GPU errors since the last call (with [`Renderer::capture_errors`]), each
    /// distinct message once with how many times it happened.
    pub fn take_errors(&self) -> Vec<(String, u32)> {
        self.errors.lock().map(|mut e| std::mem::take(&mut *e).messages).unwrap_or_default()
    }

    /// The GPU adapter and backend in use, e.g. "NVIDIA GeForce RTX 5080 (Vulkan)".
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// The graphics API under the renderer (on the web: `BrowserWebGpu` or `Gl`, i.e. WebGL2).
    pub fn backend(&self) -> wgpu::Backend {
        self.backend
    }

    /// The feature level this renderer draws at, decided from the adapter (see [`Tier`]).
    pub fn tier(&self) -> Tier {
        self.caps.tier
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The next frame starts afresh under [`Settings::temporal`]: nothing of the frames before is
    /// carried into it. For a camera cut the renderer would not see as one (it takes a turn of more
    /// than `temporal::CUT_TURN` or a step of more than `temporal::CUT_STEP` in a frame for one).
    pub fn cut(&mut self) {
        if let Some(temporal) = &mut self.targets.temporal {
            temporal.cut();
        }
        if let Some(screen) = &mut self.targets.screen {
            screen.forget();
        }
        if let Some(air) = &mut self.air {
            air.forget();
        }
    }

    /// The size the scene is drawn at: [`Renderer::size`] under [`Settings::render_scale`].
    pub fn render_size(&self) -> (u32, u32) {
        render_size((self.width, self.height), self.settings.render_scale, self.max_dimension)
    }

    /// Whether passes are timed on the GPU (the adapter has timestamp queries; see
    /// [`Renderer::gpu_timings`]).
    pub fn gpu_timed(&self) -> bool {
        self.profiler.timed()
    }

    /// The GPU time, pass by pass, of the newest real-time frame whose timestamps have come back
    /// (a few frames after it was drawn; nothing waits for them). `None` until one has, and
    /// always on an adapter without timestamp queries. A CPU rasteriser's times measure its own
    /// emulation only.
    pub fn gpu_timings(&mut self) -> Option<&GpuTimings> {
        self.profiler.collect(&self.device)
    }

    /// The CPU time, step by step, of the last real-time frame ([`Renderer::render`],
    /// [`Renderer::draw`]): waiting for the surface, preparing, encoding each pass, submitting and
    /// presenting (`timing`). Empty in the browser.
    pub fn cpu_timings(&self) -> &CpuTimings {
        self.profiler.cpu()
    }

    /// The newest GPU timing already collected by [`Renderer::gpu_timings`].
    pub fn latest_gpu_timings(&self) -> Option<&GpuTimings> {
        self.profiler.latest()
    }

    /// The glances at frames' finished pictures that came back since the last call, oldest first
    /// (a few frames after each was drawn; nothing waits for them): each one's mean luma and
    /// shares of dark and bright pixels (`glance`). The first call starts glancing, so it answers
    /// nothing; a surface that cannot be copied from, or of another format than 8-bit RGBA or
    /// BGRA, never answers.
    pub fn glances(&mut self) -> Vec<Glance> {
        let format = match &self.output {
            Output::Surface { config, .. } => config.format,
            Output::Image { texture } => texture.format(),
        };
        self.glancer.get_or_insert_with(glance::Glancer::new).collect(&self.device, format)
    }

    /// Picture the next frame drawn about `width` pixels wide (no wider than it is), as `tag`: a
    /// copy of its finished picture's rows, read back without waiting (`snap`), that a later call
    /// of [`Renderer::snaps`] answers. A picture asked for and not yet drawn is asked for no more.
    pub fn snap(&mut self, width: u32, tag: u64) {
        self.snapper.get_or_insert_with(snap::Snapper::new).want(width, tag);
    }

    /// The pictures asked for ([`Renderer::snap`]) that came back since the last call, a few frames
    /// after each was drawn; nothing waits for them. A surface that cannot be copied from, or of
    /// another format than 8-bit RGBA or BGRA, never answers.
    pub fn snaps(&mut self) -> Vec<Snap> {
        let format = match &self.output {
            Output::Surface { config, .. } => config.format,
            Output::Image { texture } => texture.format(),
        };
        let Some(snapper) = &mut self.snapper else { return Vec::new() };
        snapper.collect(&self.device, format)
    }

    /// What the last real-time frame drew, pass by pass, with its lights and sizes.
    /// Draws grouped in one multi-draw command still count individually.
    pub fn frame_stats(&self) -> &FrameStats {
        self.profiler.stats()
    }

    /// The local lights the last frame shaded with, in the layout the shaders read
    /// ([`GpuLight`]): at `High` every light its clusters list, the most important first (the
    /// same list as lights_high.wgsl's `lights`, binding 20, for a technique of its own: a
    /// reflection, a water surface); at `Fallback` the steady few, faded as they come and go.
    pub fn local_lights(&self) -> &[GpuLight] {
        &self.local.shaded
    }

    /// What GPU-driven culling kept, from the newest frame whose counts have come back (`High`;
    /// None at `Fallback`, which culls on the CPU).
    pub fn cull_stats(&self) -> Option<CullStats> {
        self.meshes.cull_stats()
    }

    /// The block-compressed formats model textures may come in ([`Prepared::compressed`]): those
    /// the adapter decodes, at every tier.
    pub fn compressed_formats(&self) -> Vec<BlockFormat> {
        BlockFormat::ALL.into_iter().filter(|&f| self.device.features().contains(models::block_feature(f))).collect()
    }

    /// What the renderer holds for its settings: pipelines, shader modules, and the targets
    /// sized to the output with the shadow atlas and the shelter map (see [`Footprint`]).
    pub fn footprint(&self) -> Footprint {
        let textures = self
            .targets
            .textures
            .iter()
            .chain([&self.shadow_atlas.texture, &self.shelter.texture])
            .chain(self.shadow_cache.iter().map(|c| &c.atlas.texture));
        let textures: Vec<&wgpu::Texture> = textures
            .chain(self.indirect.gpu.iter().flat_map(indirect::Gpu::textures))
            .chain(self.lens.iter().flat_map(post::LensGpu::textures))
            .collect();
        let tier = self.caps.tier;
        let cache = self.shadow_cache.as_ref().is_some_and(|c| c.built());
        Footprint {
            pipelines: self.pipelines.cache.values().filter(|p| p.get().is_some()).count()
                + if cache { shadow_cache::PIPELINES } else { 0 },
            shader_modules: self.pipelines.shaders.values().filter(|s| s.module.get().is_some()).count()
                + cache as usize,
            shader_bytes: self.pipelines.shaders.values().filter_map(|s| Some(s.module.get()?.1)).sum::<usize>()
                + if cache { shadow_cache::ShadowCache::shader_bytes(tier) } else { 0 },
            bindings: view_b_entries(tier, self.pipelines.want.variant(tier)).len()
                + if self.lens.is_some() { post::LENS_BINDINGS } else { 0 },
            targets: textures.len(),
            target_bytes: textures.iter().map(|t| memory::texture_bytes(t)).sum(),
        }
    }

    /// Bytes GPU-driven culling's depth pyramid takes on the GPU.
    pub fn hiz_bytes(&self) -> u64 {
        self.meshes.hiz_bytes()
    }

    /// What building this renderer compiled ahead, each pipeline timed (once: later calls answer
    /// nothing).
    pub fn take_compiles(&mut self) -> Vec<startup::Compile> {
        std::mem::take(&mut self.compiles)
    }

    /// Every shader module the pipelines drawn with are made from, by label, with its bytes of
    /// WGSL as assembled.
    pub fn shader_bytes(&self) -> Vec<(&'static str, usize)> {
        self.pipelines.shader_bytes()
    }

    /// The next build of the world's passes, reusing every pipeline already built: first the
    /// essential ones (what the world's first frame draws: [`Renderer::world_ready`] once they are
    /// installed), then, once those are installed, all of them ([`Renderer::world_whole`]); then
    /// none. A pass not built yet is not drawn meanwhile.
    pub fn prepare_world(&mut self) -> Option<PipelineBuild> {
        if !self.world {
            self.world = true;
            self.whole = false;
        } else if !self.whole && self.pipelines.want.world {
            self.whole = true;
        } else {
            return None;
        }
        self.pipeline_build(self.wanted())
    }

    /// Whether the world can be drawn: its essential passes are installed.
    pub fn world_ready(&self) -> bool {
        self.pipelines.want.world
    }

    /// Whether every one of the world's passes is installed: nothing it draws is left out for a
    /// pipeline still compiling.
    pub fn world_whole(&self) -> bool {
        // (Not while the layered pipelines build: `Renderer::upload_layered_mesh`.)
        self.pipelines.want.world && self.pipelines.want.whole && (self.pipelines.want.layered || !self.layered)
    }

    /// The quality settings asked for (multisampling included while its pipelines build).
    pub fn settings(&self) -> Settings {
        Settings { msaa: self.wanted_msaa, flat: self.wanted_flat, ..self.settings }
    }

    /// What the scene is drawn into ([`scene_format`]), as the pipelines are built for it.
    fn scene_format(&self) -> wgpu::TextureFormat {
        scene_format(self.pipelines.want.flat, self.output_format(self.pipelines.want.flat), self.caps.hdr)
    }

    /// What a frame is drawn onto the output as: on the Flat path the surface's sRGB view where it
    /// has one (so the scene, encoded as it is drawn, can go straight to it), else its format.
    pub(crate) fn output_format(&self, flat: bool) -> wgpu::TextureFormat {
        if flat { self.srgb_view.unwrap_or(self.format) } else { self.format }
    }

    /// The pipelines the settings asked for draw with, and with the world's passes the layered
    /// scans' once there is one.
    fn wanted(&self) -> Want {
        let settings = self.settings().want(self.world, matches!(self.output, Output::Image { .. }));
        Want { whole: self.whole, layered: self.world && self.layered, ..settings }
    }

    /// A build of `want`'s pipelines from the current ones, unless one is running for it already.
    fn pipeline_build(&mut self, want: Want) -> Option<PipelineBuild> {
        if self.building == Some(want) {
            return None;
        }
        self.building = Some(want);
        Some(PipelineBuild {
            pipeline_cache: self.pipeline_cache.clone(),
            renderer: self.id,
            device: self.device.clone(),
            ahead: self.ahead.clone(),
            layouts: self.layouts.clone(),
            caps: self.caps,
            format: self.output_format(want.flat),
            want,
            previous: self.pipelines.clone(),
        })
    }

    /// Change quality settings and wait for all of them to apply: [`Renderer::change_settings`]
    /// then, when pipelines change, them built and installed. For tools; a client that keeps
    /// drawing meanwhile runs the [`PipelineBuild`] itself.
    pub async fn set_settings(&mut self, settings: Settings) {
        if let Some(build) = self.change_settings(settings) {
            let set = build.build().await;
            self.install_pipelines(set);
        }
    }

    /// Change quality settings; what the adapter cannot do stays off. Everything applies now
    /// but what needs pipelines built or dropped (multisampling, a feature switched on or off):
    /// that applies when the returned build's [`PipelineSet`] is
    /// [installed](Self::install_pipelines), which compiles only the pipelines that change and
    /// drops those no longer used. Until then the renderer draws with the multisampling it has,
    /// and without a feature whose pipelines are not built yet. Settings as they are already
    /// change nothing.
    pub fn change_settings(&mut self, settings: Settings) -> Option<PipelineBuild> {
        // Every mesh is uploaded in the vertex format the renderer was built with.
        let settings =
            Settings { packed_vertices: self.settings.packed_vertices, ..settings.clamped(self.caps, self.max_dimension) };
        self.wanted_msaa = settings.msaa;
        self.wanted_flat = settings.flat;
        self.apply_settings(Settings { msaa: self.settings.msaa, flat: self.settings.flat, ..settings });
        let want = self.wanted();
        if want == self.pipelines.want {
            self.building = None;
            return None;
        }
        self.pipeline_build(want)
    }

    /// Take pipelines a [`PipelineBuild`] made: drawn with from the next frame if they are still
    /// what the settings ask for, else dropped. Ignored if they were built for another renderer
    /// (one lost since).
    pub fn install_pipelines(&mut self, set: PipelineSet) {
        if set.renderer != self.id {
            return;
        }
        if self.building == Some(set.pipelines.want) {
            self.building = None;
        }
        // A build begun before the first layered mesh was uploaded lacks only the layered
        // pipelines: it is installed, and they are built after it (`Renderer::build_layered`).
        let wanted = self.wanted();
        let lacking = Want { layered: false, ..wanted };
        if set.pipelines.want != wanted && set.pipelines.want != lacking {
            return;
        }
        let (msaa, flat) = (set.pipelines.want.msaa, set.pipelines.want.flat);
        let tier = self.caps.tier;
        let rebind = !same_bindings(self.pipelines.want.variant(tier), set.pipelines.want.variant(tier));
        self.pipelines = set.pipelines;
        if let Some(cache) = &mut self.shadow_cache {
            cache.forget();
        }
        // The lens's resources live while the post module reads them.
        if self.pipelines.post_module.variant.lens != self.lens.is_some() {
            self.remake_lens(self.settings.local_exposure);
        }
        // The scene's bindings follow the pipelines' variant (unless the settings just made
        // the targets anew with it).
        if !self.apply_settings(Settings { msaa, flat, ..self.settings }) && rebind {
            self.rebuild_targets();
        }
        self.build_layered();
    }

    /// The lens's resources made anew while the post module reads them, none otherwise.
    fn remake_lens(&mut self, local: bool) {
        self.lens = self.layouts.lens.as_ref().filter(|_| self.pipelines.post_module.variant.lens).map(|layout| {
            let mut gpu = post::LensGpu::new(&self.device, &self.queue, layout, self.pipeline_cache.clone(), local);
            gpu.bind(&self.device, &self.targets.metered());
            gpu
        });
    }

    /// Draw with `settings` (`msaa` matching the pipelines), rebuilding what they change: whether
    /// the targets were made anew.
    fn apply_settings(&mut self, settings: Settings) -> bool {
        let old = self.settings;
        if old == settings {
            return false;
        }
        self.settings = settings;
        if settings.vfx_volumes == VolumeDetail::Off {
            self.volumes.release();
        }
        // Flags and cascade counts only change uniforms/passes. Reallocating the entire
        // framebuffer for them stalls the driver and throws away otherwise reusable targets.
        self.scene_key = None;
        let atlas = shadow_atlas_tile(&settings);
        if shadow_atlas_tile(&old) != atlas {
            self.shadow_atlas = create_shadow_atlas(&self.device, atlas);
        }
        // The shadow maps are made afresh: nothing they held, or were held at, is kept.
        self.held_cascades.clear();
        if settings.shadow_cache != self.shadow_cache.is_some() || shadow_atlas_tile(&old) != atlas {
            self.shadow_cache = settings.shadow_cache.then(|| {
                shadow_cache::ShadowCache::new(
                    &self.device,
                    self.caps.tier,
                    atlas,
                    SHADOW_FORMAT,
                    self.pipeline_cache.clone(),
                )
            });
        }
        if let Some(cache) = &mut self.shadow_cache {
            cache.forget();
        }
        let shelter = shelter_size(&settings, self.lean_shelter, self.max_dimension, self.sheltered);
        if shelter != self.shelter_size {
            self.shelter_size = shelter;
            self.shelter = Tex::new(&self.device, "shelter", (shelter, shelter), SHADOW_FORMAT, 1);
        }
        if old.gpu_timing != settings.gpu_timing {
            self.profiler = timing::Profiler::new(&self.device, &self.queue, self.caps.tier, settings.gpu_timing);
        } else {
            self.profiler.invalidate(self.submitted_frames + 1);
        }
        let heroes = settings.hero_shadows > 0;
        let hero_atlas = (old.hero_shadows > 0) != heroes;
        if hero_atlas && let Some(gpu) = &mut self.local.gpu {
            gpu.set_heroes(&self.device, heroes);
        }
        if settings.temporal != self.temporal.is_some() {
            self.temporal = settings.temporal.then(|| temporal::TemporalGpu::new(&self.device, self.pipeline_cache.clone()));
            self.moved.forget();
        }
        if settings.screen_light() != self.screen.is_some() {
            self.screen = settings
                .screen_light()
                .then(|| screen_light::ScreenLight::new(&self.device, self.pipeline_cache.clone()));
        }
        if old.local_exposure != settings.local_exposure && self.lens.is_some() {
            self.remake_lens(settings.local_exposure);
        }
        if (settings.motion_blur > 0.0) != self.blur.is_some() {
            self.blur = (settings.motion_blur > 0.0)
                .then(|| motion_blur::MotionBlur::new(&self.device, self.pipeline_cache.clone()));
        }
        // The sky's environment map is made with the tables it shares an array with (the panorama in
        // the sky's place kept).
        let environment = old.environment != settings.environment;
        if let (true, Some(air)) = (environment, &mut self.air) {
            let panorama = air.panorama.take();
            *air = air::AirTables::new(&self.device, &self.queue, self.pipeline_cache.clone(), settings.environment);
            air.panorama = panorama;
        }
        let probes = old.probes != settings.probes;
        if probes {
            self.indirect.set_volume(&self.device, settings.probes);
        }
        if hero_atlas
            || probes
            || environment
            || TargetKey::of(&old) != TargetKey::of(&settings)
            || shadow_atlas_tile(&old) != atlas
            || shelter_size(&old, self.lean_shelter, self.max_dimension, self.sheltered) != shelter
        {
            self.rebuild_targets();
            return true;
        }
        false
    }

    /// Match the target to a new size in physical pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.clamp(1, self.max_dimension), height.clamp(1, self.max_dimension));
        if (width, height) == (self.width, self.height) {
            return;
        }
        (self.width, self.height) = (width, height);
        match &mut self.output {
            Output::Surface { surface, config } => {
                config.width = width;
                config.height = height;
                surface.configure(&self.device, config);
            }
            Output::Image { texture } => std::mem::replace(texture, create_image(&self.device, width, height)).destroy(),
        }
        self.rebuild_targets();
    }

    /// The targets made anew, the old destroyed (gpu.rs, *What is let go is destroyed*): what
    /// reads them is made anew with them, or here (the lens), or before the next frame records
    /// anything (culling's depth pyramid).
    fn rebuild_targets(&mut self) {
        self.scene_key = None;
        let targets = self.new_targets();
        let old = std::mem::replace(&mut self.targets, targets);
        // The temporal history outlives a change of render scale (temporal.rs).
        if let (Some(old), Some(new)) = (&old.temporal, &mut self.targets.temporal) {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            new.carry(&mut encoder, old);
            self.queue.submit([encoder.finish()]);
        }
        old.destroy();
        if let Some(lens) = &mut self.lens {
            lens.bind(&self.device, &self.targets.metered());
        }
    }

    /// Targets for the output, settings and pipelines as the renderer holds them.
    fn new_targets(&self) -> Targets {
        create_targets(
            &self.device,
            &self.layouts,
            self.caps,
            &self.settings,
            self.render_size(),
            matches!(self.output, Output::Image { .. }),
            self.target_inputs(),
        )
    }

    /// Rebuild group 0 when a scene texture changes without resizing the targets.
    fn rebind_scene(&mut self) {
        let inputs = self.target_inputs();
        let view_b = crate::targets::scene_group(
            &self.device,
            &inputs,
            &self.targets.ao_view,
            self.targets.air.as_ref(),
            inputs.view_buffer,
            "view and lighting",
        );
        // The sky the environment map is captured from.
        if let (Some(tables), Some(frame)) = (&self.air, &mut self.targets.air) {
            tables.rebind_sky(frame, pipelines::view_entry(&self.view_buffer), &self.scene_buffer);
        }
        self.targets.view_b = view_b;
        self.scene_key = None;
    }

    /// What the targets and the scene's group 0 are made from, as the renderer holds it.
    fn target_inputs(&self) -> TargetInputs<'_> {
        TargetInputs {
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
            temporal: self.temporal.as_ref(),
            screen: self.screen.as_ref(),
            blur: self.blur.as_ref(),
            scene_format: self.scene_format(),
            view_b: (&self.pipelines.view_b, self.pipelines.want.variant(self.caps.tier)),
        }
    }
}

/// The six planes (a, b, c, d; inside where a·x + b·y + c·z + d ≥ 0, normalised) of the frustum
/// of `view_proj` (column-major, clip depth 0..1 either way round), as the renderer culls with them.
pub fn frustum_planes(view_proj: &[[f32; 4]; 4]) -> [[f32; 4]; 6] {
    let m = Mat4(*view_proj);
    let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
    let add = |a: [f32; 4], b: [f32; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
    let sub = |a: [f32; 4], b: [f32; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
    [add(r3, r0), sub(r3, r0), add(r3, r1), sub(r3, r1), r2, sub(r3, r2)].map(|p| {
        let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-12);
        p.map(|v| v / len)
    })
}

/// The views a frame with sun shadows culls for, as the renderer builds them: the frustum of
/// `camera` seen at `aspect`, then the caster prism of each of `cascades` shadow cascades reaching
/// `distance` metres for a sun shining from `sun`, `tile` texels a side. For tools and the
/// performance guards (`bench/`): what a shadowed frame culls against.
pub fn shadowed_views(
    camera: &Camera,
    aspect: f32,
    sun: [f32; 3],
    distance: f32,
    cascades: usize,
    tile: u32,
) -> Vec<MeshView> {
    let CameraAxes { forward, right, up } = camera.axes();
    let view = Mat4::look_at(camera.eye, camera.target, up);
    let projection = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far);
    let shape = shadow::CameraShape {
        eye: camera.eye,
        forward,
        right,
        up,
        tan_half_fov: (camera.fov_y * 0.5).tan(),
        aspect,
        near: camera.near,
    };
    let sun = normalize_or_zero(sun);
    let basis = shadow::light_basis(sun);
    let mut views = vec![MeshView::new(frustum_planes(&projection.mul(&view).0))];
    views.extend(
        shadow::cascades(&shape, sun, distance, cascades, tile).iter().map(|c| MeshView::new(c.planes(&basis))),
    );
    views
}

// ---- layouts and pipelines ------------------------------------------------------------------

// ---- targets --------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    /// Every shader's copy of sRGB's transfer curve is one text (integra_math::color's curve,
    /// `srgb_decode` and `srgb_encode`), the same in every module set that has it: the scene's
    /// (common.wgsl), the composite's (post.wgsl) and the interface's (ui.wgsl).
    #[test]
    fn every_shader_draws_with_the_one_srgb_curve() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        let mut copies: std::collections::BTreeMap<&str, Vec<(String, String)>> = Default::default();
        let mut pending = vec![dir.clone()];
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "wgsl") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for name in ["srgb_decode", "srgb_encode"] {
                if let Some(at) = text.find(&format!("fn {name}(")) {
                    let end = at + text[at..].find("\n}").expect("a function's end") + 2;
                    let file = path.strip_prefix(&dir).unwrap().to_string_lossy().into_owned();
                    copies.entry(name).or_default().push((file, text[at..end].to_owned()));
                }
            }
        }
        let expected: [(&str, &[&str]); 2] =
            [("srgb_decode", &["common.wgsl", "post.wgsl", "ui.wgsl"]), ("srgb_encode", &["post.wgsl"])];
        for (name, files) in expected {
            let found = &copies[name];
            for file in files {
                assert!(found.iter().any(|(f, _)| f == file), "{file} has no `{name}`");
            }
            for (file, body) in found {
                assert_eq!(body, &found[0].1, "{file}'s `{name}` differs from {}'s", found[0].0);
            }
        }
    }
}
