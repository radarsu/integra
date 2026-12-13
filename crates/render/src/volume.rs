//! **Volumes** ([`VfxVolume`], [`Settings::vfx_volumes`](crate::Settings::vfx_volumes), `High`
//! only): bodies of gas marched through for every pixel they cover, where a flipbook sprite is a
//! picture of one. The heart of a burst, a breath of fire, an orb of chakra, a cloud of smoke: seen
//! rightly from every side and from inside, cut softly by whatever stands in them, shadowing
//! themselves from the sun.
//!
//! ```text
//! a volume's box, its far faces    one fragment a pixel of its projection, whether the eye is
//!                                  outside it or in it; tested against the scene's depth at
//!                                  where the eye's ray enters it
//!   ─► the ray's span in its shape  from the eye (or the shape's bound) to the bound's far side
//!                                  or the scene's depth read back, whichever comes first
//!   ─► the march                    density from its shape and the noise; the sun through a short
//!                                  march towards it, the sky, the lamps, its own fire; laid over
//!                                  the scene premultiplied, as every soft sprite is
//! ```
//!
//! **Shadows on the scene.** Volumes shadow what they stand over from the key light ([`casters`]:
//! `volumes_shadow` in common.wgsl): each ball's or column's smooth density integrated along the
//! way to the light in closed form, for every lit point, from the scene's uniform.
//!
//! **Density.** A shape ([`VfxVolumeShape`]) gives how deep a point lies under its skin; the
//! noise presses the skin in by up to a billow's height, so the body has a surface of billows
//! (or wisps) rather than a ball with a pattern on it; finer noise frays that surface, and erosion
//! lowers all of it until nothing is left. Where the noise is wisps rather than billows the body
//! itself is broken into filaments with clear gas between them (tongues of flame, strands of
//! mist: soft strands, or sharp threads where it is ragged), and a column may break up the way its
//! gas travels ([`VfxVolume::form`]: smooth where it comes from, torn into tongues by its far
//! end). The noise is one tiling 3D texture ([`noise`]:
//! [`NOISE_SIDE`]³ RGBA8, made on the CPU when volumes are first drawn with), read in a space
//! that keeps its billows round however the volume's transform stretches it, drifting and turning
//! with [`VfxVolume::flow`].
//!
//! **Light.** What it scatters: the sun (its share past the scene's shadows and clouds taken once
//! at the volume's centre at `Lean`, and at `Full` where each of a few segments of the eye's ray
//! through it begins and ends, blended between, so a body half in a building's shadow is half
//! lit: [`VolumeDetail::segments`]; then through the volume itself along a short march towards
//! it, forward scattering, with the further bounces of light approximated so dense smoke keeps its
//! creases from going black), the sky from above and below, the lamps round it (looked up with the
//! sun's share, at its centre or along those segments), and its own fire from inside. What it gives off: where it is hot (deep under its skin, as [`VfxVolume::fire`] says
//! how much of it is; the noise breaks the temperature up too) the ramp's light, the hot gas
//! clearer than the soot round it. The temperature is counted in billows: as a volume cools its
//! billows' heads go dark first and the creases between them last, so a burst cooling shows
//! glowing creases between dark billows; a filament is hottest along its middle, and a column's
//! gas may cool the way it travels ([`VfxVolume::form`]), to dark smoke at its far end. A body
//! part cooled gets no hotter than its ramp's bright orange: the white at the top of a ramp is a
//! flash's, and a core's (`form`'s w: a heart at its hottest and densest whatever is round it, an
//! orb's). Black smoke gives no light back and none is looked for: an orb of energy is its own
//! glow, hiding what is behind it.
//!
//! **Steps.** Each ray begins a dithered part of a step in (nothing is carried over between
//! frames, so the dither is still). Where it comes out of clear air into a body thick enough to
//! show a surface, it looks for where the body begins (a bisection between that step and the one
//! before) and goes on from there, in quarter steps at first and while the body is dense: every
//! later step is then as far under the surface whatever the pixel, so thick smoke shows neither
//! the grain of the dither nor bands. Thin gas keeps its dithered steps, each of which adds
//! little.
//!
//! **Cost.** A volume costs its pixels times its steps: each step reads its noise once or twice
//! (density) and, about once a step, marches a few steps towards the sun; `Full`'s light along the
//! ray adds a fixed few lookups a pixel and only a blend a step ([`VolumeDetail::segments`]).
//! A frame draws at most [`MAX_VOLUMES`]
//! (the first claims kept, the nearest of a rank first), each over the pixels of its box only, each
//! ray over the span its shape bounds and the scene leaves (never more than twice its steps and
//! sixteen), stopping once nothing more shows through; the steps are the setting's
//! ([`VolumeDetail::steps`]), and past the frame's budget of pixels times steps
//! ([`VolumeDetail::budget`]) they are given way in the order of their claims ([`VfxVolume::rank`]:
//! whoever plays effects ranks them by what matters most to the player): the first keeps its light
//! along the ray and its steps the longest, those after it share what it leaves, down to
//! [`LEAST_STEPS`] of them ([`VolumeDetail::plan_ranks`]). One that would be marched with under
//! [`HAND_OVER`] of them is better handed over to its effect's flipbook stand-in, which whoever
//! plays effects asks of [`VolumeDetail::marched`] and crossfades ([`VfxVolume::opacity`]). They
//! are always marched into the half-resolution target
//! (`soft_half.rs`, with the flipbooks where those are drawn at half too): a quarter of the pixels,
//! laid back with a depth-aware upsample.
//! [`VfxVolume::screens`] is what a volume covers, for callers budgeting them without a GPU.
//!
//! **Order.** A kind of the soft sprites' one order (`soft_order.rs`), by their centres' depths.
//! They are laid over the scene at one place in it, with whatever else is drawn at half resolution.
//!
//! Off, and at `Fallback`: no pipeline, no noise, no group, and volumes are left out of the frame.

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{dot, sub};

use crate::fill::Screen;
use crate::vfx::{VfxVolume, VfxVolumeShape};
use crate::uploads;

/// The most volumes a frame draws (the nearest kept).
pub const MAX_VOLUMES: usize = 16;
/// The side of the noise texture, texels.
pub const NOISE_SIDE: usize = 64;
/// The least share of the setting's steps a volume is marched with, however many are in view
/// ([`VolumeDetail::budget`]): five steps across a volume at `Lean`, eight at `Full`.
pub const LEAST_STEPS: f32 = 0.15;
/// The least share of the setting's steps a volume after the frame's first claim is marched with
/// rather than handed over to what stands in for it ([`VolumeDetail::marched`]): eleven steps
/// across it at `Lean`, twenty at `Full`. Fewer, and its billows go to grain and bands where the
/// effect's lit flipbook keeps its shape for a few sprites' fill.
pub const HAND_OVER: f32 = 0.35;
/// What a pixel's scene light looked up at one more segment of its ray costs, in steps
/// ([`VolumeDetail::segments`], [`VolumeDetail::plan`]): about four. `integra vfx bench
/// --calibrate` on an RTX 3080 Laptop GPU with `Full`'s light along the ray in (November 2026,
/// `integra_vfx::GpuModel`'s fit through both sizes' bursts): a covered pixel lit along its ray
/// costs about fifteen steps more than one lit once at its volume's centre.
pub const SEGMENT_STEPS: f32 = 4.0;

/// The most volumes that shadow the scene in a frame ([`casters`]: the nearest the eye kept).
pub const MAX_CASTERS: usize = 8;
/// The share of a caster's extinction its shadow is cast with: its density as the shadow sees it
/// is smooth (1 - r² across its shape), where the march's is its shape's depth broken by billows,
/// frays and erosion, which take about two thirds of it away (judged against the march's own
/// look: a column thinning to wisps shadows no darker than it reads).
const CASTER_FILL: f32 = 0.35;
/// How much clearer hot gas is than the soot it cools into (`VOLUME_HOT_CLEAR` in
/// vfx_volume.wgsl).
const HOT_CLEAR: f32 = 0.45;

/// The volumes that shadow the scene from the key light, as `volumes_shadow` in common.wgsl reads
/// them: per caster the rows of its world-to-own-space transform, with its shape fitted to a unit
/// ball (a ball) or an infinite unit cylinder about y cut at ±1 (a column, at its mean radius), and
/// the way to the light in that space with its extinction a metre at its heart (negative for a
/// column). The light passes through each along the way to it and is dimmed by the density there,
/// integrated in closed form: no march, no texture, a few dozen operations a caster for each
/// shaded pixel. Rings and volumes that hold nothing (an orb of pure light) cast none. Writes
/// them into `out` and answers how many.
pub(crate) fn casters(volumes: &[VfxVolume], eye: [f32; 3], light: [f32; 3], out: &mut [[[f32; 4]; 4]; MAX_CASTERS]) -> usize {
    // Negated distances: the nearest first, as the descending sort orders the negations.
    let mut kept: Vec<(f32, u32)> = volumes
        .iter()
        .enumerate()
        .filter(|(_, v)| {
            v.drawable() && v.smoke[3] > 0.0 && v.shape[0].round() as u32 != VfxVolumeShape::Ring as u32
        })
        .map(|(i, v)| {
            let (centre, reach) = v.bounds();
            let away = sub(centre, eye);
            (-(dot(away, away).sqrt() - reach), i as u32)
        })
        .collect();
    crate::sort::stable_descending(&mut kept, &mut Vec::new());
    kept.truncate(MAX_CASTERS);
    for (slot, &(_, i)) in kept.iter().enumerate() {
        let v = &volumes[i as usize];
        let m = inverse(&v.transform);
        let column = v.shape[0].round() as u32 == VfxVolumeShape::Column as u32;
        // A column's radius goes from 1 at its foot to `shape.w` at its top: its mean, fitted to 1.
        let across = if column { 2.0 / (1.0 + v.shape[3].clamp(0.0, 1.0)).max(0.05) } else { 1.0 };
        let fit = [across, 1.0, across];
        let rows: [[f32; 4]; 3] =
            std::array::from_fn(|k| [m[0][k] * fit[k], m[1][k] * fit[k], m[2][k] * fit[k], m[3][k] * fit[k]]);
        let way: [f32; 3] = std::array::from_fn(|k| dot([rows[k][0], rows[k][1], rows[k][2]], light));
        let hot = if v.fire[1] > 0.0 { v.fire[2].clamp(0.0, 1.0) } else { 0.0 };
        let extinction = v.smoke[3]
            * CASTER_FILL
            * (1.0 - v.noise[2].clamp(0.0, 1.0))
            * (1.0 + (HOT_CLEAR - 1.0) * hot)
            * v.opacity.clamp(0.0, 1.0);
        out[slot] = [rows[0], rows[1], rows[2], [way[0], way[1], way[2], if column { -extinction } else { extinction }]];
    }
    kept.len()
}

/// The shader module volumes are drawn with (they read the half-resolution target's depth).
pub(crate) const MODULE: &str = "vfx volumes";

/// Whether [`VfxVolume`]s are drawn, and how finely they are marched (`High` only).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum VolumeDetail {
    /// Volumes are left out of the frame: no pipeline, no noise texture.
    Off,
    /// Fewer steps, and fewer towards the sun.
    Lean,
    /// The finest.
    #[default]
    Full,
}

impl VolumeDetail {
    /// The steps a ray takes across a volume's whole width, and the steps each of them takes
    /// towards the sun.
    pub fn steps(self) -> (u32, u32) {
        match self {
            VolumeDetail::Off => (0, 0),
            VolumeDetail::Lean => (32, 4),
            VolumeDetail::Full => (56, 5),
        }
    }

    /// The segments of a ray through a volume the scene's light on it (the sun past the scene's
    /// shadow maps and clouds, the local lights) is looked up along, at each one's ends and
    /// blended between: none at `Lean`, which takes it once at the volume's centre. At `Full`,
    /// four: five shadow-map and cloud lookups and five gathers of the lamps a pixel (about what
    /// sixteen of its steps cost: [`SEGMENT_STEPS`] a segment), and a blend of three colours a step.
    pub fn segments(self) -> u32 {
        match self {
            VolumeDetail::Off | VolumeDetail::Lean => 0,
            VolumeDetail::Full => 4,
        }
    }

    /// The most marching a frame does, in steps: the pixels its volumes' boxes cover in the target
    /// they are marched into (half the scene's resolution per side) times what each of them takes,
    /// its steps and (`Full`) its light looked up along the ray ([`VolumeDetail::plan`]). A fight
    /// with a dozen fireballs on screen costs what the budget does, not a dozen times one.
    /// Measured on an RTX 3080 Laptop GPU (`integra vfx bench --calibrate`, the bench's dense
    /// bursts covering more and more of the picture): `Lean` holds to about 2.2 ms at 1080p and
    /// 1440p; `Full` reached 3.1 ms at 1080p and 5.1 at 1440p while only its steps were counted.
    pub fn budget(self) -> f32 {
        match self {
            VolumeDetail::Off => 0.0,
            VolumeDetail::Lean => 8.0e6,
            VolumeDetail::Full => 11.0e6,
        }
    }

    /// How volumes covering `pixels` of the target they are marched into, all of one claim, are
    /// marched ([`VolumeDetail::plan_ranks`] with that one claim): the segments the scene's light
    /// is looked up along each ray and the share of the steps each takes. Past the budget the light
    /// along the ray goes first, then the steps, every volume's in proportion, down to
    /// [`LEAST_STEPS`]. What an effect's volumes cost alone (`integra_vfx::GpuModel`).
    pub fn plan(self, pixels: f32) -> (u32, f32) {
        let mut out = [(0, 0.0)];
        self.plan_ranks(&[pixels], &mut out);
        out[0]
    }

    /// How a frame's volumes are marched, held to [`VolumeDetail::budget`]: `claims` the pixels of
    /// the target they are marched into that each rank's volumes cover ([`VfxVolume::rank`]),
    /// first claim first; `out` is given for each the segments the scene's light is looked up along
    /// its rays ([`VolumeDetail::segments`]) and the share of its steps it takes. Within the budget,
    /// everything. Past it each claim in turn keeps its light along the ray (none once a claim
    /// before it has lost it), else its steps, while what it leaves lets every claim after it keep
    /// [`LEAST_STEPS`] of theirs; the first that
    /// cannot shares what is left with every claim after it in proportion, each lit once at its
    /// centre (as `Lean` lights it), down to [`LEAST_STEPS`]. So the volume that matters most to
    /// the player is the last to lose detail, and those after it give way first. With a single
    /// claim (every volume of one rank), the light along the ray goes first, then every volume's
    /// steps alike. Counting only the steps let a screen full of volumes at `Full` cost 5 ms where
    /// the budget meant about 3: a pixel's light along its ray costs [`SEGMENT_STEPS`] steps a
    /// segment however few steps it takes.
    pub fn plan_ranks(self, claims: &[f32], out: &mut [(u32, f32)]) {
        let mut k = 0;
        self.walk(claims.iter().copied(), |segments, share| {
            out[k] = (segments, share);
            k += 1;
        });
    }

    /// Which of `claims` (as [`VolumeDetail::plan_ranks`] takes them) are marched, and which hand
    /// over to what stands in for them where volumes are not drawn (an effect's lit flipbooks):
    /// the first is always marched; each after it in turn is marched if, planned beside those
    /// marched before it, it would keep at least [`HAND_OVER`] of its steps (and so would every
    /// one before it: claims sharing what is left share it alike), else handed over, those after it
    /// trying what it leaves. Within the budget every one is marched. `marched` is given each
    /// one's answer. Sixteen claims cost a few hundred multiplications: whoever plays effects asks
    /// it every frame with what it reckons each will cover.
    pub fn marched(self, claims: &[f32], marched: &mut [bool]) {
        for k in 0..claims.len() {
            marched[k] = k == 0 || {
                let mut last = (0, 0.0);
                let before = claims[..k].iter().zip(&marched[..k]).filter(|(_, m)| **m).map(|(p, _)| *p);
                self.walk(before.chain(std::iter::once(claims[k])), |segments, share| last = (segments, share));
                last.1 >= HAND_OVER
            };
        }
    }

    /// [`VolumeDetail::plan_ranks`]'s plan for `claims`, each claim's handed to `each` in order.
    fn walk(self, claims: impl Iterator<Item = f32> + Clone, mut each: impl FnMut(u32, f32)) {
        let steps = self.steps().0.max(1) as f32;
        // (No claim lit along the ray once one before it is not.)
        let mut segments = self.segments();
        let mut left = self.budget();
        let mut after: f32 = claims.clone().sum();
        let mut shared = None;
        for pixels in claims {
            if let Some(share) = shared {
                each(0, share);
                continue;
            }
            after = (after - pixels).max(0.0);
            // What every claim after it must be left: the least of its steps.
            let least = after * steps * LEAST_STEPS;
            let lit = steps + segments as f32 * SEGMENT_STEPS;
            if pixels * lit + least <= left {
                each(segments, 1.0);
                left -= pixels * lit;
            } else if pixels * steps + least <= left {
                segments = 0;
                each(0, 1.0);
                left -= pixels * steps;
            } else {
                let share = (left / ((pixels + after).max(1.0) * steps)).clamp(LEAST_STEPS, 1.0);
                shared = Some(share);
                each(0, share);
            }
        }
    }
}

/// A volume as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Record {
    to_local: [[f32; 4]; 4],
    to_world: [[f32; 4]; 4],
    smoke: [f32; 4],
    fire: [f32; 4],
    noise: [f32; 4],
    flow: [f32; 4],
    shape: [f32; 4],
    form: [f32; 4],
    /// xyz: its axes' lengths over its radius' (the noise is read in this, so billows stay round
    /// however it is stretched); w: its radius, metres.
    scale: [f32; 4],
    /// x: the share of the setting's steps it is marched with; y: -1 where its transform mirrors
    /// (its faces wind the other way); z: the segments its scene light is looked up along (0:
    /// once, at its centre); w: its opacity ([`VfxVolume::opacity`]).
    extra: [f32; 4],
}

/// The uniform block: how finely to march, and the frame's volumes in drawn order.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Block {
    /// x: steps across a volume, y: steps towards the sun (each volume's share of them and its
    /// segments are its own: [`Record::extra`]).
    march: [f32; 4],
    records: [Record; MAX_VOLUMES],
}

/// The volumes' groups: the noise and the frame's records (their group 2), and the depth they
/// stop at (their group 3: the half-resolution target's).
pub(crate) struct VolumeLayouts {
    pub(crate) records: wgpu::BindGroupLayout,
    pub(crate) depth: wgpu::BindGroupLayout,
}

pub(crate) fn layouts(device: &wgpu::Device) -> VolumeLayouts {
    let depth = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volume depth"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
    VolumeLayouts {
        records: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volumes"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                crate::pipelines::sampler_entry(1, wgpu::SamplerBindingType::Filtering),
                crate::pipelines::uniform_entry(2, false),
            ],
        }),
        depth,
    }
}

/// The group a volume reads the depth it stops at through: the half-resolution target's `depth`.
pub(crate) fn depth_group(device: &wgpu::Device, layouts: &VolumeLayouts, depth: &wgpu::TextureView) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("volume depth"),
        layout: &layouts.depth,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) }],
    })
}

/// What is on the GPU while volumes are drawn: the noise, the records, their group.
struct Gpu {
    noise: wgpu::Texture,
    records: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// This frame's volumes, farthest first, and what draws them.
#[derive(Default)]
pub(crate) struct VolumeBuffers {
    gpu: Option<Gpu>,
    keys: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    /// Each volume drawn, its centre's depth along the view (for the shared order).
    depths: Vec<f32>,
    /// What of the picture the volumes drawn cover together: their boxes' projections' bounds,
    /// x and y from -1 to 1 (y up), the lower corner then the upper (`bounds`).
    rect: [f32; 4],
    block: Option<Box<Block>>,
}

impl VolumeBuffers {
    /// This frame's volumes: those that can be drawn and are in view, farthest first, the
    /// [`MAX_VOLUMES`] of the first claims kept (the nearest of a rank first), their records
    /// written, their steps held to `detail`'s budget for a target of `pixels` in the order of their
    /// claims ([`VolumeDetail::plan_ranks`]). `detail` off (or no layout: `Fallback`) draws none
    /// and makes nothing.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: Option<&VolumeLayouts>,
        volumes: &[VfxVolume],
        screen: &Screen,
        visible: impl Fn([f32; 3], f32) -> bool,
        detail: VolumeDetail,
        pixels: f32,
    ) {
        self.depths.clear();
        let (Some(layouts), true) = (layouts, detail != VolumeDetail::Off) else {
            self.release();
            return;
        };
        // The noise and the group are made with the first frame volumes are on, not with the
        // first volume: a burst's first frame costs no more than its others.
        let gpu = self.gpu.get_or_insert_with(|| Gpu::new(device, queue, layouts));
        self.keys.clear();
        for (i, v) in volumes.iter().enumerate() {
            if v.drawable() {
                let (centre, reach) = v.bounds();
                if visible(centre, reach) {
                    self.keys.push((dot(sub(centre, screen.eye), screen.forward), i as u32));
                }
            }
        }
        if self.keys.is_empty() {
            return;
        }
        // More than can be drawn: the first claims kept, the nearest of a rank first.
        if self.keys.len() > MAX_VOLUMES {
            self.keys.sort_by(|a, b| volumes[a.1 as usize].rank.cmp(&volumes[b.1 as usize].rank).then(a.0.total_cmp(&b.0)));
            self.keys.truncate(MAX_VOLUMES);
        }
        crate::sort::stable_descending(&mut self.keys, &mut self.scratch);
        let kept = &self.keys[..];
        let block = self.block.get_or_insert_with(|| Box::new(Block::zeroed()));
        let (steps, light) = detail.steps();
        block.march = [steps as f32, light as f32, 0.0, 0.0];
        // Each rank's claim: the pixels its volumes cover.
        let mut claims = [(0u32, 0.0f32); MAX_VOLUMES];
        let mut ranks = 0;
        self.rect = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for (slot, &(depth, i)) in kept.iter().enumerate() {
            let v = &volumes[i as usize];
            let (area, rect) = covers(v, screen);
            match claims[..ranks].iter_mut().find(|c| c.0 == v.rank) {
                Some(claim) => claim.1 += area * pixels,
                None => {
                    claims[ranks] = (v.rank, area * pixels);
                    ranks += 1;
                }
            }
            self.rect = [self.rect[0].min(rect[0]), self.rect[1].min(rect[1]), self.rect[2].max(rect[2]), self.rect[3].max(rect[3])];
            block.records[slot] = record(v);
            self.depths.push(depth);
        }
        // Past the frame's budget of marching, the first claim keeps its light along the ray and
        // its steps the longest; those after it give way first.
        let claims = &mut claims[..ranks];
        claims.sort_unstable_by_key(|c| c.0);
        let covered: [f32; MAX_VOLUMES] = std::array::from_fn(|k| claims.get(k).map_or(0.0, |c| c.1));
        let mut planned = [(0u32, 0.0f32); MAX_VOLUMES];
        detail.plan_ranks(&covered[..ranks], &mut planned[..ranks]);
        for (slot, &(_, i)) in kept.iter().enumerate() {
            let rank = volumes[i as usize].rank;
            let (segments, share) = planned[claims.iter().position(|c| c.0 == rank).unwrap_or(0)];
            block.records[slot].extra[0] = share;
            block.records[slot].extra[2] = segments as f32;
        }
        let bytes = std::mem::offset_of!(Block, records) + kept.len() * size_of::<Record>();
        uploads::write_buffer(queue, &gpu.records, 0, &bytemuck::bytes_of(&**block)[..bytes]);
    }

    /// Let go of the noise and the records (volumes switched off).
    pub(crate) fn release(&mut self) {
        self.depths.clear();
        if let Some(gpu) = self.gpu.take() {
            gpu.noise.destroy();
            gpu.records.destroy();
        }
    }

    /// Each volume drawn, its centre's depth along the view, farthest first.
    pub(crate) fn depths(&self) -> &[f32] {
        &self.depths
    }

    /// The pixels of a picture `size` the volumes drawn cover together (x, y from its top left,
    /// width, height), a few pixels wider each way for the upsample's reach; none when none is
    /// drawn. The passes at half resolution that carry only volumes are cut to it.
    pub(crate) fn bounds(&self, size: (u32, u32)) -> Option<[u32; 4]> {
        let r = self.rect;
        if self.depths.is_empty() || r[0] > r[2] || r[1] > r[3] {
            return None;
        }
        const PAD: f32 = 4.0;
        let (w, h) = (size.0 as f32, size.1 as f32);
        let x0 = ((r[0] * 0.5 + 0.5) * w - PAD).floor().clamp(0.0, w);
        let x1 = ((r[2] * 0.5 + 0.5) * w + PAD).ceil().clamp(0.0, w);
        let y0 = ((0.5 - r[3] * 0.5) * h - PAD).floor().clamp(0.0, h);
        let y1 = ((0.5 - r[1] * 0.5) * h + PAD).ceil().clamp(0.0, h);
        (x1 > x0 && y1 > y0).then(|| [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
    }

    /// `count` volumes from `start` in drawn order: `library` the VFX's group (its ramps),
    /// `depth` the group of the depth they stop at.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        library: &wgpu::BindGroup,
        depth: &wgpu::BindGroup,
        start: u32,
        count: u32,
    ) {
        let Some(gpu) = &self.gpu else { return };
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, library, &[]);
        pass.set_bind_group(2, &gpu.group, &[]);
        pass.set_bind_group(3, depth, &[]);
        pass.draw(0..36, start..start + count);
    }

    /// Whether the noise is on the GPU (tests).
    #[cfg(test)]
    pub(crate) fn made(&self) -> bool {
        self.gpu.is_some()
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        if let Some(gpu) = &self.gpu {
            walk.texture(crate::GpuUse::Tables, &gpu.noise);
            walk.buffer(crate::GpuUse::Frame, &gpu.records);
        }
    }
}

impl Gpu {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &VolumeLayouts) -> Gpu {
        let levels = noise();
        let noise = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("volume noise"),
            size: wgpu::Extent3d { width: NOISE_SIDE as u32, height: NOISE_SIDE as u32, depth_or_array_layers: NOISE_SIDE as u32 },
            mip_level_count: levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (mip, level) in levels.iter().enumerate() {
            let side = (NOISE_SIDE >> mip) as u32;
            uploads::write_texture(
                queue,
                wgpu::TexelCopyTextureInfo {
                    texture: &noise,
                    mip_level: mip as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                level,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: side },
            );
        }
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("volume noise"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let records = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("volumes"),
            size: size_of::<Block>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = noise.create_view(&wgpu::TextureViewDescriptor::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("volumes"),
            layout: &layouts.records,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: records.as_entire_binding() },
            ],
        });
        Gpu { noise, records, group }
    }
}

/// The lengths of a transform's three axes.
fn axes(t: &[[f32; 4]; 4]) -> [f32; 3] {
    std::array::from_fn(|i| dot([t[i][0], t[i][1], t[i][2]], [t[i][0], t[i][1], t[i][2]]).sqrt())
}

/// The determinant of a transform's axes (its volume's, and its handedness).
pub(crate) fn determinant(t: &[[f32; 4]; 4]) -> f32 {
    let (a, b, c) = (t[0], t[1], t[2]);
    a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1]) + c[0] * (a[1] * b[2] - a[2] * b[1])
}

/// The inverse of an affine transform (column-major, its last row 0 0 0 1).
fn inverse(t: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let (a, b, c) = (t[0], t[1], t[2]);
    let cross = |u: [f32; 4], v: [f32; 4]| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let inv = 1.0 / determinant(t);
    // The rows of the inverse of [a b c] are the cross products of its columns over its determinant.
    let rows = [cross(b, c), cross(c, a), cross(a, b)].map(|r| [r[0] * inv, r[1] * inv, r[2] * inv]);
    let p = [t[3][0], t[3][1], t[3][2]];
    let moved = rows.map(|r| -dot(r, p));
    [
        [rows[0][0], rows[1][0], rows[2][0], 0.0],
        [rows[0][1], rows[1][1], rows[2][1], 0.0],
        [rows[0][2], rows[1][2], rows[2][2], 0.0],
        [moved[0], moved[1], moved[2], 1.0],
    ]
}

/// Its radius, metres: what its noise's scale is counted across (a ball's mean axis; a column's
/// or a ring's across its y).
fn radius(v: &VfxVolume) -> f32 {
    let [x, y, z] = axes(&v.transform);
    if v.shape[0].round() as u32 == VfxVolumeShape::Ball as u32 { (x + y + z) / 3.0 } else { (x + z) * 0.5 }
}

fn record(v: &VfxVolume) -> Record {
    let lengths = axes(&v.transform);
    let radius = radius(v).max(1e-6);
    Record {
        to_local: inverse(&v.transform),
        to_world: v.transform,
        smoke: v.smoke,
        fire: v.fire,
        noise: v.noise,
        flow: v.flow,
        shape: v.shape,
        form: v.form,
        scale: [lengths[0] / radius, lengths[1] / radius, lengths[2] / radius, radius],
        extra: [1.0, determinant(&v.transform).signum(), 0.0, v.opacity.clamp(0.0, 1.0)],
    }
}

/// The share of the picture `v`'s box covers as `screen` sees it (1: all of it): its far faces'
/// projections, clipped to the picture, which is what is shaded; and their bounds (x and y from -1
/// to 1, y up: the lower corner, then the upper).
fn covers(v: &VfxVolume, screen: &Screen) -> (f32, [f32; 4]) {
    let t = &v.transform;
    let world = |p: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|k| t[0][k] * p[0] + t[1][k] * p[1] + t[2][k] * p[2] + t[3][k])
    };
    // The eye in its own space: a face is a far one while the eye is on its inner side.
    let inv = inverse(t);
    let e = screen.eye;
    let eye: [f32; 3] = std::array::from_fn(|k| inv[0][k] * e[0] + inv[1][k] * e[1] + inv[2][k] * e[2] + inv[3][k]);
    // A point as the picture has it: (x, y, w), in view while |x|, |y| <= w and w > 0.
    let clip = |p: [f32; 3]| {
        let d = sub(world(p), screen.eye);
        let w = dot(d, screen.forward);
        [dot(d, screen.right) / (screen.tan_half * screen.aspect), dot(d, screen.up) / screen.tan_half, w]
    };
    // The planes a polygon is cut by: before the eye, and the picture's four edges.
    let planes: [[f32; 3]; 5] = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, -1.0, 1.0]];
    let mut area = 0.0;
    let mut rect = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let (mut polygon, mut cut) = (Vec::with_capacity(12), Vec::with_capacity(12));
    for axis in 0..3 {
        for side in [-1.0f32, 1.0] {
            if eye[axis] * side >= 1.0 {
                continue;
            }
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            polygon.clear();
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut p = [0.0; 3];
                (p[axis], p[u], p[w]) = (side, a, b);
                polygon.push(clip(p));
            }
            for (k, plane) in planes.iter().enumerate() {
                // (A little before the eye, so nothing divides by nothing.)
                let inside = |p: &[f32; 3]| dot(*p, *plane) - if k == 0 { 1e-4 } else { 0.0 };
                cut.clear();
                for i in 0..polygon.len() {
                    let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
                    let (dp, dq) = (inside(&p), inside(&q));
                    if dp >= 0.0 {
                        cut.push(p);
                    }
                    if (dp >= 0.0) != (dq >= 0.0) {
                        let f = dp / (dp - dq);
                        cut.push(std::array::from_fn(|c| p[c] + (q[c] - p[c]) * f));
                    }
                }
                std::mem::swap(&mut polygon, &mut cut);
            }
            let mut twice = 0.0;
            for i in 0..polygon.len() {
                let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
                twice += p[0] / p[2] * (q[1] / q[2]) - q[0] / q[2] * (p[1] / p[2]);
                let (x, y) = (p[0] / p[2], p[1] / p[2]);
                rect = [rect[0].min(x), rect[1].min(y), rect[2].max(x), rect[3].max(y)];
            }
            // The picture is two by two in these coordinates.
            area += twice.abs() * 0.5 / 4.0;
        }
    }
    (area, rect)
}

impl VfxVolume {
    /// The screens' worth of pixels marched for it as `camera` sees it on a picture `aspect` wide
    /// for its height: the share of the picture its box's projection covers, clipped to the
    /// picture (0: out of view; 1: all of it, as when the eye is inside). What it costs is this
    /// times the steps it is marched with ([`VolumeDetail::steps`]), a quarter of it with
    /// [`Settings::vfx_resolution`](crate::Settings::vfx_resolution) at half; for callers
    /// holding their volumes to a budget without a GPU. Nothing for one that cannot be drawn.
    pub fn screens(&self, camera: &crate::Camera, aspect: f32) -> f32 {
        if !self.drawable() {
            return 0.0;
        }
        let crate::CameraAxes { forward, right, up } = camera.axes();
        covers(self, &Screen { eye: camera.eye, forward, right, up, tan_half: (camera.fov_y * 0.5).tan(), aspect }).0
    }
}

// ---- noise --------------------------------------------------------------------------------------

fn hash(x: u32, y: u32, z: u32, seed: u32) -> u32 {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ z.wrapping_mul(0xcb1a_b31f) ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// Gradient noise of `cells` lattice cells a side, tiling, over a `side`³ grid: about -1..1.
fn gradient(side: usize, cells: usize, seed: u32, out: &mut [f32], weight: f32) {
    const WAYS: [[f32; 3]; 12] = [
        [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0], [1.0, -1.0, 0.0], [-1.0, -1.0, 0.0],
        [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0],
        [0.0, 1.0, 1.0], [0.0, -1.0, 1.0], [0.0, 1.0, -1.0], [0.0, -1.0, -1.0],
    ];
    let lattice: Vec<u8> = (0..cells * cells * cells)
        .map(|i| (hash((i % cells) as u32, (i / cells % cells) as u32, (i / (cells * cells)) as u32, seed) % 12) as u8)
        .collect();
    // Along one axis: for each texel, its cell, the next (wrapped), how far between and its fade.
    let step = cells as f32 / side as f32;
    let along: Vec<(usize, usize, f32, f32)> = (0..side)
        .map(|i| {
            let p = (i as f32 + 0.5) * step;
            let (c, f) = (p.floor() as usize % cells, p - p.floor());
            (c, (c + 1) % cells, f, f * f * f * (f * (f * 6.0 - 15.0) + 10.0))
        })
        .collect();
    for z in 0..side {
        let (z0, z1, fz, wz) = along[z];
        for y in 0..side {
            let (y0, y1, fy, wy) = along[y];
            let row = &mut out[(z * side + y) * side..][..side];
            let corner = |zc: usize, yc: usize| (zc * cells + yc) * cells;
            let (c00, c01, c10, c11) = (corner(z0, y0), corner(z0, y1), corner(z1, y0), corner(z1, y1));
            for (x, value) in row.iter_mut().enumerate() {
                let (x0, x1, fx, wx) = along[x];
                let at = |base: usize, xc: usize, dx: f32, dy: f32, dz: f32| {
                    let g = WAYS[lattice[base + xc] as usize];
                    g[0] * dx + g[1] * dy + g[2] * dz
                };
                let a = at(c00, x0, fx, fy, fz) + (at(c00, x1, fx - 1.0, fy, fz) - at(c00, x0, fx, fy, fz)) * wx;
                let b = at(c01, x0, fx, fy - 1.0, fz) + (at(c01, x1, fx - 1.0, fy - 1.0, fz) - at(c01, x0, fx, fy - 1.0, fz)) * wx;
                let c = at(c10, x0, fx, fy, fz - 1.0) + (at(c10, x1, fx - 1.0, fy, fz - 1.0) - at(c10, x0, fx, fy, fz - 1.0)) * wx;
                let d = at(c11, x0, fx, fy - 1.0, fz - 1.0)
                    + (at(c11, x1, fx - 1.0, fy - 1.0, fz - 1.0) - at(c11, x0, fx, fy - 1.0, fz - 1.0)) * wx;
                let (ab, cd) = (a + (b - a) * wy, c + (d - c) * wy);
                *value += (ab + (cd - ab) * wz) * weight;
            }
        }
    }
}

/// Cell noise of `cells` cells a side, tiling, over a `side`³ grid: 1 at each cell's point,
/// falling to 0 a cell's width from the nearest (rounded billows with creases between them).
fn billows(side: usize, cells: usize, seed: u32, out: &mut [f32], weight: f32) {
    let unit = |h: u32| (h & 0xffff) as f32 / 65536.0;
    let points: Vec<[f32; 3]> = (0..cells * cells * cells)
        .map(|i| {
            let (x, y, z) = ((i % cells) as u32, (i / cells % cells) as u32, (i / (cells * cells)) as u32);
            [unit(hash(x, y, z, seed)), unit(hash(x, y, z, seed ^ 0x51ed)), unit(hash(x, y, z, seed ^ 0xa3c1))]
        })
        .collect();
    let step = cells as f32 / side as f32;
    let wrap = |c: usize, o: usize| (c + cells + o - 1) % cells;
    for z in 0..side {
        let pz = (z as f32 + 0.5) * step;
        let (cz, fz) = (pz.floor() as usize, pz - pz.floor());
        // How far a neighbouring cell is at the least, squared, along each axis.
        let gz = [fz * fz, 0.0, (1.0 - fz) * (1.0 - fz)];
        for y in 0..side {
            let py = (y as f32 + 0.5) * step;
            let (cy, fy) = (py.floor() as usize, py - py.floor());
            let gy = [fy * fy, 0.0, (1.0 - fy) * (1.0 - fy)];
            let row = &mut out[(z * side + y) * side..][..side];
            for (x, value) in row.iter_mut().enumerate() {
                let px = (x as f32 + 0.5) * step;
                let (cx, fx) = (px.floor() as usize, px - px.floor());
                let gx = [fx * fx, 0.0, (1.0 - fx) * (1.0 - fx)];
                // Its own cell first, then only the neighbours that could hold a nearer point.
                let own = points[(cz * cells + cy) * cells + cx];
                let mut best = (own[0] - fx).powi(2) + (own[1] - fy).powi(2) + (own[2] - fz).powi(2);
                for k in 0..3 {
                    for j in 0..3 {
                        let least = gz[k] + gy[j];
                        if least >= best {
                            continue;
                        }
                        let base = (wrap(cz, k) * cells + wrap(cy, j)) * cells;
                        for i in 0..3 {
                            if least + gx[i] >= best || (i == 1 && j == 1 && k == 1) {
                                continue;
                            }
                            let p = points[base + wrap(cx, i)];
                            let (dx, dy, dz) =
                                (p[0] + i as f32 - 1.0 - fx, p[1] + j as f32 - 1.0 - fy, p[2] + k as f32 - 1.0 - fz);
                            best = best.min(dx * dx + dy * dy + dz * dz);
                        }
                    }
                }
                *value += (1.0 - best.sqrt().min(1.0)) * weight;
            }
        }
    }
}

/// The noise every volume reads: [`NOISE_SIDE`]³ RGBA8 texels and its smaller levels (each half
/// the side of the one before), tiling every way, the same on every machine.
///
/// - r: wisps, a fractal sum of gradient noise (four lattice cells a tile at its coarsest);
/// - g: billows, a fractal sum of cell noise (four cells a tile at its coarsest): rounded heads
///   with creases between them, a cauliflower;
/// - b: finer billows (eight cells a tile), for fraying a surface;
/// - a: wisps again, from elsewhere in the tile (what breaks the temperature up, and holes).
pub fn noise() -> Vec<Vec<u8>> {
    let side = NOISE_SIDE;
    let count = side * side * side;
    let mut wisps = vec![0f32; count];
    gradient(side, 4, 11, &mut wisps, 0.56);
    gradient(side, 8, 12, &mut wisps, 0.28);
    gradient(side, 16, 13, &mut wisps, 0.16);
    let (mut coarse, mut fine) = (vec![0f32; count], vec![0f32; count]);
    billows(side, 4, 21, &mut coarse, 1.0);
    billows(side, 8, 22, &mut fine, 0.62);
    billows(side, 16, 23, &mut fine, 0.38);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut top = vec![0u8; count * 4];
    for z in 0..side {
        for y in 0..side {
            for x in 0..side {
                let i = (z * side + y) * side + x;
                // The same wisps a long way round the tile, its axes turned.
                let j = (((x + 29) % side) * side + (z + 41) % side) * side + (y + 13) % side;
                // A billow's height is how near its point is; raised a little so the heads are full.
                let head = |v: f32| (v * 1.25).min(1.0);
                let billow = 0.62 * head(coarse[i]) + 0.38 * fine[i];
                top[i * 4..i * 4 + 4].copy_from_slice(&[
                    byte(0.5 + wisps[i] * 0.95),
                    byte(billow * 1.18 - 0.02),
                    byte(fine[i] * 1.5 - 0.1),
                    byte(0.5 + wisps[j] * 0.95),
                ]);
            }
        }
    }
    let mut levels = vec![top];
    let mut s = side;
    while s > 8 {
        let h = s / 2;
        let above = levels.last().expect("a level");
        let mut level = vec![0u8; h * h * h * 4];
        for z in 0..h {
            for y in 0..h {
                for x in 0..h {
                    for c in 0..4 {
                        let mut sum = 0u32;
                        for o in 0..8 {
                            let (sx, sy, sz) = (x * 2 + (o & 1), y * 2 + (o >> 1 & 1), z * 2 + (o >> 2));
                            sum += u32::from(above[((sz * s + sy) * s + sx) * 4 + c]);
                        }
                        level[((z * h + y) * h + x) * 4 + c] = ((sum + 4) / 8) as u8;
                    }
                }
            }
        }
        levels.push(level);
        s = h;
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera;

    fn at(position: [f32; 3], size: [f32; 3]) -> [[f32; 4]; 4] {
        [[size[0], 0.0, 0.0, 0.0], [0.0, size[1], 0.0, 0.0], [0.0, 0.0, size[2], 0.0], [position[0], position[1], position[2], 1.0]]
    }

    #[test]
    fn an_inverse_undoes_its_transform() {
        // Turned, stretched, moved.
        let (c, s) = (0.6f32.cos(), 0.6f32.sin());
        let t = [[2.0 * c, 2.0 * s, 0.0, 0.0], [-0.5 * s, 0.5 * c, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0], [4.0, -1.0, 7.0, 1.0]];
        let inv = inverse(&t);
        for p in [[0.3, -0.7, 0.2], [1.0, 1.0, -1.0]] {
            let w: [f32; 3] = std::array::from_fn(|k| t[0][k] * p[0] + t[1][k] * p[1] + t[2][k] * p[2] + t[3][k]);
            let back: [f32; 3] = std::array::from_fn(|k| inv[0][k] * w[0] + inv[1][k] * w[1] + inv[2][k] * w[2] + inv[3][k]);
            assert!((0..3).all(|k| (back[k] - p[k]).abs() < 1e-5), "{p:?} → {back:?}");
        }
    }

    #[test]
    fn a_volume_covers_its_box_s_share_of_the_picture_and_all_of_it_from_inside() {
        let camera = Camera { eye: [0.0, 0.0, 10.0], target: [0.0; 3], fov_y: 0.8, near: 0.1, far: 100.0, up: Camera::UP };
        let ball = |position, size| VfxVolume::new(VfxVolumeShape::Ball, at(position, [size; 3]), 1.0);
        // A box two metres across seen face on from ten: its far faces fill its outline, which is
        // its near face's (at nine), on a picture 2·9·tan(0.4) high there.
        let high = 2.0 * 9.0 * 0.4f32.tan();
        let (one, expected) = (ball([0.0; 3], 1.0).screens(&camera, 1.5), 4.0 / (high * high * 1.5));
        assert!((one - expected).abs() < 0.02 * expected, "{one} against {expected}");
        // Twice the size, four times the pixels and more (its near face is nearer).
        let two = ball([0.0; 3], 2.0).screens(&camera, 1.5);
        assert!(two > 4.0 * one && two < 6.0 * one, "{two} against {one}");
        // Its middle on the picture's edge (10·tan(0.4)·1.5 to the side at its depth): about half.
        let edge = ball([10.0 * 0.4f32.tan() * 1.5, 0.0, 0.0], 1.0).screens(&camera, 1.5);
        assert!(edge > 0.35 * one && edge < 0.65 * one, "{edge} against {one}");
        // The eye inside it: the whole picture, once. Behind the eye, or out of view: nothing.
        assert!((ball([0.0, 0.0, 10.0], 3.0).screens(&camera, 1.5) - 1.0).abs() < 1e-3);
        assert_eq!(ball([0.0, 0.0, 30.0], 1.0).screens(&camera, 1.5), 0.0);
        assert_eq!(ball([90.0, 0.0, 0.0], 1.0).screens(&camera, 1.5), 0.0);
        // Seen corner on it covers more than face on, never more than its faces together.
        let turned = Camera { eye: [6.0, 6.0, 6.0], ..camera };
        let corner = ball([0.0; 3], 1.0).screens(&turned, 1.5);
        assert!(corner > one && corner < 3.0 * one, "{corner} against {one}");
        // One that cannot be drawn costs nothing.
        assert_eq!(ball([0.0; 3], 0.0).screens(&camera, 1.5), 0.0);
    }

    #[test]
    fn a_volume_that_cannot_be_drawn_is_not() {
        let whole = VfxVolume::new(VfxVolumeShape::Ball, at([0.0; 3], [1.0; 3]), 1.0);
        assert!(whole.drawable());
        let nan = f32::NAN;
        assert!(!VfxVolume { transform: at([nan, 0.0, 0.0], [1.0; 3]), ..whole }.drawable());
        assert!(!VfxVolume { smoke: [0.5, nan, 0.5, 1.0], ..whole }.drawable());
        assert!(!VfxVolume { fire: [0.0, 1.0, nan, 0.0], ..whole }.drawable());
        assert!(!VfxVolume { noise: [nan, 0.5, 0.0, 0.0], ..whole }.drawable());
        assert!(!VfxVolume { flow: [0.0, f32::INFINITY, 0.0, 0.0], ..whole }.drawable());
        assert!(!VfxVolume { shape: [0.0, nan, 0.0, 1.0], ..whole }.drawable());
        assert!(!VfxVolume { form: [0.0, 0.0, nan, 0.0], ..whole }.drawable());
        // Nothing of it: no smoke and no fire, eaten away, or flat.
        assert!(!VfxVolume { smoke: [0.5, 0.5, 0.5, 0.0], ..whole }.drawable());
        assert!(VfxVolume { smoke: [0.5, 0.5, 0.5, 0.0], ..whole }.with_fire(0, 1.0, 1.0).drawable());
        assert!(!whole.with_noise(2.0, 0.5, 1.0, 0.0).drawable());
        assert!(!VfxVolume { transform: at([0.0; 3], [1.0, 0.0, 1.0]), ..whole }.drawable());
    }

    /// The volumes that shadow the scene: the nearest the eye, no more than [`MAX_CASTERS`],
    /// neither rings nor what holds no smoke; each a ball's rows that put its centre at 0 and its
    /// skin at 1, with the way to the light in its own space and its extinction (a column's
    /// negative, fitted to its mean radius).
    #[test]
    fn the_nearest_balls_and_columns_cast_shadows_and_rings_do_not() {
        let mut volumes: Vec<VfxVolume> =
            (0..12).map(|i| VfxVolume::new(VfxVolumeShape::Ball, at([i as f32 * 10.0, 2.0, 0.0], [2.0; 3]), 4.0)).collect();
        volumes.push(VfxVolume::new(VfxVolumeShape::Ring, at([0.0, 0.0, 1.0], [2.0; 3]), 4.0));
        volumes.push(VfxVolume::new(VfxVolumeShape::Ball, at([0.0, 0.0, 2.0], [1.0; 3]), 0.0).with_fire(0, 1.0, 1.0));
        volumes.push(VfxVolume::new(VfxVolumeShape::Column, at([5.0, 0.0, 0.0], [1.0, 3.0, 1.0]), 4.0).with_shape(0.5, 0.0, 0.0));
        let mut out = [[[0.0f32; 4]; 4]; MAX_CASTERS];
        let n = casters(&volumes, [0.0, 2.0, -5.0], [0.0, 1.0, 0.0], &mut out);
        assert_eq!(n, MAX_CASTERS, "at most {MAX_CASTERS}");
        let local = |c: &[[f32; 4]; 4], p: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|k| c[k][0] * p[0] + c[k][1] * p[1] + c[k][2] * p[2] + c[k][3])
        };
        // The nearest ball first: its centre at 0, its skin at 1, the light straight up its y.
        assert!(near(local(&out[0], [0.0, 2.0, 0.0]), [0.0; 3]));
        assert!(near(local(&out[0], [2.0, 2.0, 0.0]), [1.0, 0.0, 0.0]));
        assert!(near([out[0][3][0], out[0][3][1], out[0][3][2]], [0.0, 0.5, 0.0]));
        assert!(out[0][3][3] > 0.0);
        // The column next, fitted to its mean radius (a cone to a point: half its foot's).
        assert!(out[1][3][3] < 0.0, "a column's extinction is negative: {:?}", out[1][3]);
        assert!(near(local(&out[1], [5.5, 0.0, 0.0]), [1.0, 0.0, 0.0]));
        // The farthest balls, the ring and the ball of fire alone are left out.
        for c in &out[..n] {
            let centre = local(c, [0.0, 0.0, 1.0]);
            assert!(!near(centre, [0.0; 3]), "the ring casts none");
            assert!(!near(local(c, [0.0, 0.0, 2.0]), [0.0; 3]), "nor fire with no smoke");
            assert!(!near(local(c, [110.0, 2.0, 0.0]), [0.0; 3]), "nor the farthest");
        }
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    #[test]
    fn the_noise_tiles_fills_its_range_and_is_the_same_every_time() {
        let start = std::time::Instant::now();
        let levels = noise();
        eprintln!("the volumes' noise ({NOISE_SIDE}³ RGBA8 and its levels) made in {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
        assert_eq!(levels.len(), 4);
        assert_eq!(levels[0].len(), NOISE_SIDE.pow(3) * 4);
        assert_eq!(levels[3].len(), 8usize.pow(3) * 4);
        assert_eq!(levels, noise(), "the same every time");
        let top = &levels[0];
        let s = NOISE_SIDE;
        let texel = |x: usize, y: usize, z: usize, c: usize| f32::from(top[((z % s * s + y % s) * s + x % s) * 4 + c]);
        for c in 0..4 {
            let values: Vec<f32> = (0..s * s * s).map(|i| f32::from(top[i * 4 + c])).collect();
            let mean = values.iter().sum::<f32>() / values.len() as f32;
            let (low, high) = values.iter().fold((255.0f32, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
            let clipped = values.iter().filter(|&&v| v == 0.0 || v == 255.0).count() as f32 / values.len() as f32;
            eprintln!("channel {c}: mean {mean:.0}, {low:.0}..{high:.0}, {:.1}% clipped", clipped * 100.0);
            assert!(low < 40.0 && high > 215.0, "channel {c} fills its range: {low}..{high}");
            assert!(mean > 80.0 && mean < 175.0, "channel {c} is centred: {mean}");
            assert!(clipped < 0.06, "channel {c} is not clipped: {clipped}");
            // Across the tile's seam a texel differs from its neighbour no more than inside it.
            let step = |x: usize, axis: usize| {
                let mut sum = 0.0;
                for a in 0..s {
                    for b in 0..s {
                        let (p, q) = match axis {
                            0 => ((x, a, b), (x + 1, a, b)),
                            1 => ((a, x, b), (a, x + 1, b)),
                            _ => ((a, b, x), (a, b, x + 1)),
                        };
                        sum += (texel(p.0, p.1, p.2, c) - texel(q.0, q.1, q.2, c)).abs();
                    }
                }
                sum / (s * s) as f32
            };
            for axis in 0..3 {
                let (seam, inside) = (step(s - 1, axis), step(s / 2 + 3, axis));
                assert!(seam < inside * 1.6 + 2.0, "channel {c} tiles along axis {axis}: {seam} at the seam, {inside} inside");
            }
        }
    }

    #[test]
    fn a_frame_past_its_budget_loses_the_light_along_its_rays_then_steps() {
        let work = |detail: VolumeDetail, pixels: f32| {
            let (segments, share) = detail.plan(pixels);
            pixels * (detail.steps().0 as f32 * share + segments as f32 * SEGMENT_STEPS)
        };
        // Within its budget, everything.
        assert_eq!(VolumeDetail::Full.plan(50_000.0), (4, 1.0));
        assert_eq!(VolumeDetail::Lean.plan(50_000.0), (0, 1.0));
        // Past it, `Full` lights each volume once at its centre before it takes fewer steps...
        assert_eq!(VolumeDetail::Full.plan(190_000.0), (0, 1.0), "the light goes first");
        // ...and then holds to its budget, as `Lean` does, until the least steps.
        for detail in [VolumeDetail::Lean, VolumeDetail::Full] {
            for pixels in [300_000.0, 600_000.0, 1_000_000.0, 3_000_000.0] {
                let w = work(detail, pixels);
                let least = pixels * detail.steps().0 as f32 * LEAST_STEPS;
                assert!(w <= detail.budget() * 1.0001 || w <= least * 1.0001, "{detail:?} at {pixels} pixels: {w} steps");
            }
        }
    }

    /// The pixel-steps a plan marches (`claims` the pixels of each).
    fn marched_steps(detail: VolumeDetail, claims: &[f32]) -> (Vec<(u32, f32)>, f32) {
        let mut plan = vec![(0, 0.0); claims.len()];
        detail.plan_ranks(claims, &mut plan);
        let steps = detail.steps().0 as f32;
        let work = claims.iter().zip(&plan).map(|(p, (segments, share))| p * (steps * share + *segments as f32 * SEGMENT_STEPS)).sum();
        (plan, work)
    }

    /// Past the budget the first claim keeps its light along the ray and its steps while every
    /// claim after it can keep the least of theirs; those after share what it leaves, alike, and
    /// the frame holds to its budget as it did. One claim is planned as all the frame's volumes
    /// were before they were ranked.
    #[test]
    fn the_first_claim_keeps_its_detail_and_those_after_it_give_way() {
        let full = VolumeDetail::Full;
        // Within the budget, everything, whatever the ranks.
        assert_eq!(marched_steps(full, &[40_000.0, 30_000.0, 20_000.0]).0, vec![(4, 1.0); 3]);
        // A big impact and three smaller: 20 million pixel-steps lit along the ray, past the 11
        // million. All alike lost their light and took seven tenths of their steps; ranked, the
        // first keeps both and the three after share the rest, alike.
        let claims = [100_000.0, 60_000.0, 60_000.0, 60_000.0];
        let alike = full.plan(claims.iter().sum());
        assert_eq!(alike.0, 0);
        let (ranked, work) = marched_steps(full, &claims);
        assert_eq!(ranked[0], (4, 1.0), "the first keeps its light along the ray and its steps");
        assert!(ranked[1..].iter().all(|r| *r == ranked[1]), "those after share alike: {ranked:?}");
        assert!(ranked[1].0 == 0 && ranked[1].1 < alike.1, "and give way: {ranked:?} against {alike:?}");
        assert!((work - full.budget()).abs() < full.budget() * 1e-4, "held to the budget: {work}");
        // Each claim in turn: where what the first leaves keeps the second whole, it is whole.
        assert_eq!(marched_steps(full, &[60_000.0; 4]).0[..2], [(4, 1.0); 2]);
        // A first claim too big to be lit along the ray keeps its steps, and none after it is lit.
        assert_eq!(marched_steps(full, &[160_000.0, 20_000.0]).0, vec![(0, 1.0); 2]);
        let (plan, _) = marched_steps(full, &[180_000.0, 40_000.0]);
        assert_eq!(plan[0], (0, 1.0));
        assert!(plan[1].0 == 0 && (LEAST_STEPS..1.0).contains(&plan[1].1), "{plan:?}");
        // One past the budget even alone shares it with all after, down to the least.
        let (plan, _) = marched_steps(VolumeDetail::Lean, &[3_000_000.0, 10_000.0]);
        assert_eq!(plan, vec![(0, LEAST_STEPS); 2]);
        // One claim: as before ranks, the light first, then the steps alike.
        for pixels in [50_000.0, 190_000.0, 300_000.0, 3_000_000.0] {
            let (segments, share) = full.plan(pixels);
            let steps = full.steps().0 as f32;
            let lit = steps + full.segments() as f32 * SEGMENT_STEPS;
            let expected = if pixels * lit <= full.budget() {
                (full.segments(), 1.0)
            } else {
                (0, (full.budget() / pixels / steps).clamp(LEAST_STEPS, 1.0))
            };
            assert_eq!((segments, share), expected, "{pixels} pixels");
        }
    }

    /// A claim after the first is marched while, beside the claims marched before it, it keeps
    /// at least [`HAND_OVER`] of its steps; one that would not hands over to its stand-in, and the
    /// smaller ones after it may still have what it leaves. The first is always marched; within
    /// the budget, all are.
    #[test]
    fn a_claim_the_march_would_starve_hands_over_and_those_after_it_try_what_it_leaves() {
        let lean = VolumeDetail::Lean;
        let marched = |claims: &[f32]| {
            let mut m = vec![false; claims.len()];
            lean.marched(claims, &mut m);
            m
        };
        assert_eq!(marched(&[50_000.0, 50_000.0, 50_000.0]), [true; 3], "within the budget");
        assert_eq!(marched(&[]), Vec::<bool>::new());
        // 8 million pixel-steps at 32 steps a pixel: 250 000 pixels marched whole. The first takes
        // 200 000; a second of 200 000 would share the 50 000 left (under a third of its steps)...
        assert_eq!(marched(&[200_000.0, 200_000.0]), [true, false]);
        // ...but a small third fits what the second left.
        assert_eq!(marched(&[200_000.0, 200_000.0, 30_000.0]), [true, false, true]);
        // The first is marched however big.
        assert_eq!(marched(&[5_000_000.0, 1_000.0]), [true, false]);
        // Every one marched keeps at least `HAND_OVER` of its steps.
        let claims = [120_000.0, 90_000.0, 60_000.0, 60_000.0, 40_000.0, 10_000.0];
        let m = marched(&claims);
        let kept: Vec<f32> = claims.iter().zip(&m).filter(|(_, m)| **m).map(|(p, _)| *p).collect();
        let (plan, work) = marched_steps(lean, &kept);
        assert!(m.iter().any(|m| !m), "some hand over: {m:?}");
        assert!(plan.iter().all(|(_, share)| *share >= HAND_OVER), "{plan:?}");
        assert!(work <= lean.budget() * 1.0001, "{work}");
    }

    /// Past [`MAX_VOLUMES`] the first claims are drawn (the nearest of a rank first), and each
    /// is marched as its rank's claim is planned; a volume's opacity is in its record and in its
    /// shadow.
    #[test]
    fn a_volume_s_rank_and_opacity_reach_its_record_and_its_shadow() {
        let ball = VfxVolume::new(VfxVolumeShape::Ball, at([0.0, 2.0, 0.0], [1.0; 3]), 4.0);
        assert_eq!(record(&ball.with_opacity(0.4)).extra[3], 0.4);
        assert_eq!(record(&ball.with_opacity(3.0)).extra[3], 1.0, "never more than whole");
        assert!(!ball.with_opacity(0.0).drawable(), "nothing of it drawn");
        let mut out = [[[0.0f32; 4]; 4]; MAX_CASTERS];
        casters(&[ball], [0.0, 2.0, -5.0], [0.0, 1.0, 0.0], &mut out);
        let whole = out[0][3][3];
        casters(&[ball.with_opacity(0.5)], [0.0, 2.0, -5.0], [0.0, 1.0, 0.0], &mut out);
        assert!((out[0][3][3] - whole * 0.5).abs() < 1e-6, "its shadow fades with it");
    }
}
