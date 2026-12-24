//! Indirect light from irradiance probes: how much of the sky a point near the town sees, and the
//! light the sunlit (and lamplit) surfaces round it throw back into the shade, bounce after
//! bounce.
//!
//! A caller places probes and traces them against its own geometry once
//! ([`Renderer::add_probes`](crate::Renderer::add_probes)): a [`ProbeSet`] is lighting-free, so
//! nothing is traced again when the light changes. Each [`Probe`] sits on a world lattice of
//! [`SPACING`] and holds, for each of the fixed [`ray_directions`], what that ray meets: the sky
//! ([`SKY`]) or a [`Surfel`], a patch of surface shared by every ray that meets it, with its
//! albedo, its normal, how open to the sky it is, which of the fixed [`sun_bins`] reach the sky
//! from it (so the sun can stand anywhere), and the lamp light it receives (lamps do not move;
//! most light as [`Lighting::lamps`] says, a room's at every hour).
//!
//! The renderer relights the probes on the CPU when the sun or the sky changes enough to see
//! (each surfel's light from the sun, the sky and the lamps, then the light each probe's rays
//! bring to a surface facing each of the six ways along the axes: an ambient cube, [`Cube`]), as
//! the difference from the open sky's, so a probe that sees only sky changes nothing. Each side
//! of the cube sums its rays under the clamped cosine, as a surface facing that way is lit, so a
//! ray met by something bright or dark changes only the sides that face it: no side is darkened
//! by light that falls on the other side of the probe (as harmonics of so low an order would
//! ring), and none goes below black. Each ray stands for its share of the sky by the sky's mean
//! over it ([`sky_shares`]), not by the sky along the ray alone. A surfel also takes the light of
//! the probe in front of it ([`Surfel::probe`]) and throws it on, [`BOUNCES`] times over: what
//! comes in through a doorway or a paper window lights the floor, and the floor the walls and the
//! ceiling, as a room is lit, rather than one bounce leaving all of it black but the patch the
//! sun falls on. The probes near the camera are written into a 3D volume of the lattice ([`VOLUME`] cells, moved with hysteresis), and every lit surface at
//! [`Tier::High`](crate::Tier::High) reads it (indirect.wgsl `probe_at`): its diffuse sky light
//! and its sky reflections, faded out at the volume's edges. Cells a caller leaves out read as
//! open sky; cells inside solids and under the ground take a neighbour's light
//! ([`ProbeSet::fills`]) so that interpolation does not bleed the sky in. At `Fallback`, and
//! with [`Settings::probes`](crate::Settings::probes) off, nothing is read:
//! surfaces keep their own baked occlusion.

use std::f32::consts::PI;

use bytemuck::{Pod, Zeroable};

use crate::lighting::{Lighting, sky_radiance};
use crate::uploads;

/// Rays each probe holds, one per [`ray_directions`] entry.
pub const RAYS: usize = 32;
/// Directions over the upper hemisphere a [`Surfel::sun`] mask answers for ([`sun_bins`]).
pub const SUN_BINS: usize = 32;
/// The probe lattice's pitch, metres: a probe stands at every [`ProbeSet::centre`] of a cell.
pub const SPACING: f32 = 2.0;
/// Lattice cells of the volume round the camera, along x, y and z.
pub const VOLUME: [u32; 3] = [96, 24, 96];
/// How far the camera may move from the volume's centre before it is moved, metres.
const RECENTRE: f32 = 16.0;
/// What a ray that meets the sky holds instead of a surfel's index.
pub const SKY: u16 = u16::MAX;

/// `count` directions spread evenly over the sphere (`upper`: over the hemisphere above the
/// horizon), on a spherical Fibonacci spiral.
fn spiral<const N: usize>(upper: bool) -> [[f32; 3]; N] {
    let golden = PI * (3.0 - 5.0f32.sqrt());
    std::array::from_fn(|i| {
        let t = (i as f32 + 0.5) / N as f32;
        let y = if upper { 1.0 - t } else { 1.0 - 2.0 * t };
        let r = (1.0 - y * y).max(0.0).sqrt();
        let a = golden * i as f32;
        [r * a.cos(), y, r * a.sin()]
    })
}

/// The directions a probe's rays go, each standing for an equal share of the sphere.
pub fn ray_directions() -> [[f32; 3]; RAYS] {
    spiral::<RAYS>(false)
}

/// The directions over the hemisphere above the horizon a surfel's sun mask answers for, each an
/// equal share of it.
pub fn sun_bins() -> [[f32; 3]; SUN_BINS] {
    spiral::<SUN_BINS>(true)
}

/// Times the light the probes gather is thrown on again by the surfaces round them, after its
/// first bounce off what the sun, the sky and the lamps light.
pub const BOUNCES: usize = 3;

/// A patch of surface probe rays meet, as lit as its light says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surfel {
    /// Linear RGB.
    pub albedo: [f32; 3],
    /// Unit, out of the surface.
    pub normal: [f32; 3],
    /// How much of the sky it sees, cosine-weighted, 0..1.
    pub open: f32,
    /// Bit `k`: the sky in direction `sun_bins()[k]` is in sight from it.
    pub sun: u32,
    /// Light from lamps falling on it, as a white diffuse surface reflects it (irradiance / π),
    /// linear RGB: of those lit as the evening is ([`Lighting::lamps`]), and of those lit at
    /// every hour (a room's).
    pub lamp: [f32; 3],
    pub always: [f32; 3],
    /// The probe of its set in front of it, whose light falls on it and is thrown on (an index
    /// into [`ProbeSet::probes`]), or [`Surfel::ALONE`].
    pub probe: u32,
    /// A share of the open sky's light it shows besides its own along each ray that meets it, 0..1:
    /// a caller's lift for what an eye adapted to where it is sees (a room's dark). It is shown,
    /// not thrown on.
    pub fill: f32,
}

impl Surfel {
    /// No probe of its set in front of it: lit by the sun, the sky and the lamps alone.
    pub const ALONE: u32 = u32::MAX;
}

/// One probe: its lattice cell and what each of its rays meets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    pub cell: [i32; 3],
    /// Per [`ray_directions`] entry: the index of the surfel it meets, or [`SKY`].
    pub rays: [u16; RAYS],
}

/// Probes placed and traced together (a town's chunk), lighting-free.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProbeSet {
    pub surfels: Vec<Surfel>,
    pub probes: Vec<Probe>,
    /// Cells that hold no probe of their own but take a probe's light (an index into `probes`):
    /// those inside solids and under the ground, next to probes.
    pub fills: Vec<([i32; 3], u32)>,
}

impl ProbeSet {
    /// The cell a world point is in.
    pub fn cell_of(p: [f32; 3]) -> [i32; 3] {
        p.map(|c| (c / SPACING).round() as i32)
    }

    /// A cell's probe position, world metres.
    pub fn centre(cell: [i32; 3]) -> [f32; 3] {
        cell.map(|c| c as f32 * SPACING)
    }

    /// What it holds in memory, bytes.
    pub fn bytes(&self) -> usize {
        self.surfels.len() * size_of::<Surfel>()
            + self.probes.len() * size_of::<Probe>()
            + self.fills.len() * size_of::<([i32; 3], u32)>()
    }

    /// The lowest and highest cell of its probes and fills.
    fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let mut lo = [i32::MAX; 3];
        let mut hi = [i32::MIN; 3];
        for c in self.probes.iter().map(|p| p.cell).chain(self.fills.iter().map(|f| f.0)) {
            for k in 0..3 {
                lo[k] = lo[k].min(c[k]);
                hi[k] = hi[k].max(c[k]);
            }
        }
        (lo, hi)
    }
}

/// A set of probes added together ([`Renderer::add_probes`](crate::Renderer::add_probes)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProbesId(usize);

/// What the renderer holds of probes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProbeStats {
    pub sets: usize,
    pub probes: usize,
    pub surfels: usize,
    /// The sets' own memory and their relit light, bytes.
    pub bytes: usize,
    /// The GPU volume's size, bytes (none below `High`).
    pub volume_bytes: usize,
    /// Times the probes were relit, and the volume rewritten, since the renderer was made.
    pub relights: u64,
    pub uploads: u64,
}

/// Light falling on a surface facing each way along the axes, +x, −x, +y, −y, +z, −z: irradiance
/// / π, linear RGB, as `sh_irradiance` gives it. Between them, a surface facing `n` takes each
/// axis's side its normal leans to by the square of that component ([`Cube::at`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Cube(pub(crate) [[f32; 3]; 6]);

impl Cube {
    /// The six ways its sides face.
    const AXES: [[f32; 3]; 6] =
        [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];

    /// Its light on a surface facing unit `n` (common.wgsl `ambient_light`).
    pub(crate) fn at(&self, n: [f32; 3]) -> [f32; 3] {
        let c = &self.0;
        let side = |k: usize| if n[k] >= 0.0 { c[2 * k] } else { c[2 * k + 1] };
        std::array::from_fn(|i| (0..3).map(|k| n[k] * n[k] * side(k)[i]).sum())
    }
}

/// Texels a cell of the volume takes: the cube's eighteen values, four to a texel, each texel in
/// a slab of its own beside the others along x (indirect.wgsl `PROBE_SLABS`).
const SLABS: u32 = 5;

struct Stored {
    set: ProbeSet,
    /// Per probe, its light less the open sky's; `None` until relit.
    light: Option<Vec<Cube>>,
    bounds: ([i32; 3], [i32; 3]),
}

/// What the probes were last relit for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    sun: [f32; 3],
    sun_light: [f32; 3],
    sky: [[f32; 3]; 3],
    haze: f32,
    /// How lit the lamps are ([`Lighting::lamps`]).
    lamps: f32,
}

impl Key {
    fn of(lighting: &Lighting) -> Key {
        let s = &lighting.sun;
        Key {
            sun: integra_math::vec::normalize_or_zero(s.direction),
            sun_light: s.color.map(|c| c * s.intensity),
            sky: [lighting.sky.zenith, lighting.sky.horizon, lighting.sky.ground],
            haze: lighting.sky.haze,
            lamps: lighting.lamps,
        }
    }

    /// Whether lighting at `other` would look the same: the sun within a fraction of a degree,
    /// colours within a few percent.
    fn close(&self, other: &Key) -> bool {
        let dot = (0..3).map(|k| self.sun[k] * other.sun[k]).sum::<f32>();
        let near = |a: [f32; 3], b: [f32; 3]| {
            let scale = a.iter().chain(&b).fold(1e-3f32, |m, v| m.max(v.abs()));
            (0..3).all(|k| (a[k] - b[k]).abs() <= scale * 0.02)
        };
        dot > 0.99996
            && near(self.sun_light, other.sun_light)
            && (0..3).all(|k| near(self.sky[k], other.sky[k]))
            && (self.haze - other.haze).abs() < 0.01
            && (self.lamps - other.lamps).abs() < 0.02
    }
}

/// The probe volume's uniform (indirect.wgsl `ProbeVolume`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Uniform {
    /// xyz: the world position of cell (0, 0, 0)'s probe; w: 1 / spacing.
    origin: [f32; 4],
    /// xyz: cells along each axis; w: 1 when the volume is read.
    size: [f32; 4],
}

/// The volume on the GPU, at `High`.
pub(crate) struct Gpu {
    /// The whole volume (probes on), or a one-cell stand-in that keeps `High`'s bindings and
    /// holds nothing (probes off: `Settings::probes`).
    full: bool,
    /// Its cells' [`SLABS`] side by side along x.
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    last: Option<Uniform>,
}

impl Gpu {
    fn new(device: &wgpu::Device, full: bool) -> Gpu {
        let [x, y, z] = if full { VOLUME } else { [1; 3] };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probes"),
            size: wgpu::Extent3d { width: x * SLABS, height: y, depth_or_array_layers: z },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("probes"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe volume"),
            size: size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Gpu { full, texture, view, sampler, uniform, last: None }
    }

    /// Its texture, for [`crate::Renderer::footprint`].
    pub(crate) fn textures(&self) -> &[wgpu::Texture] {
        std::slice::from_ref(&self.texture)
    }

    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.texture(crate::GpuUse::Tables, &self.texture);
        walk.buffer(crate::GpuUse::Frame, &self.uniform);
    }

    /// Its bindings in the view-and-lighting group.
    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 3] {
        [
            wgpu::BindGroupEntry { binding: 14, resource: self.uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 15, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 16, resource: wgpu::BindingResource::TextureView(&self.view) },
        ]
    }
}

/// The view-and-lighting group's entries for the volume, at `High` (indirect.wgsl).
pub(crate) fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 3] {
    [
        wgpu::BindGroupLayoutEntry {
            binding: 14,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 15,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 16,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        },
    ]
}

/// Every probe set, their light, and the volume.
pub(crate) struct Indirect {
    sets: Vec<Option<Stored>>,
    key: Option<Key>,
    /// The volume's lowest cell, and whether what is in it is out of date.
    origin: Option<[i32; 3]>,
    dirty: bool,
    pub(crate) gpu: Option<Gpu>,
    relights: u64,
    uploads: u64,
}

impl Indirect {
    /// At `high`, the volume itself where the probes are `on`, else its stand-in.
    pub(crate) fn new(device: &wgpu::Device, high: bool, on: bool) -> Indirect {
        Indirect {
            sets: Vec::new(),
            key: None,
            origin: None,
            dirty: true,
            gpu: high.then(|| Gpu::new(device, on)),
            relights: 0,
            uploads: 0,
        }
    }

    /// The volume allocated (`on`) or freed for its stand-in, at `High`; what it held is
    /// uploaded again when it is next read. The view-and-lighting group must be bound again.
    pub(crate) fn set_volume(&mut self, device: &wgpu::Device, on: bool) {
        if let Some(gpu) = &mut self.gpu
            && gpu.full != on
        {
            *gpu = Gpu::new(device, on);
            self.origin = None;
            self.dirty = true;
        }
    }

    /// Take over the probes of `lost` (a renderer's whose device is gone), as they were lit:
    /// written into this one's volume when it is next read (`keep.rs`).
    pub(crate) fn take_over(&mut self, lost: Indirect) {
        assert!(self.sets.is_empty(), "probes are taken over by a renderer that holds none");
        (self.sets, self.key, self.relights, self.uploads) = (lost.sets, lost.key, lost.relights, lost.uploads);
        self.origin = None;
        self.dirty = true;
    }

    pub(crate) fn add(&mut self, set: ProbeSet) -> ProbesId {
        let bounds = set.bounds();
        self.sets.push(Some(Stored { set, light: None, bounds }));
        self.dirty = true;
        ProbesId(self.sets.len() - 1)
    }

    pub(crate) fn remove(&mut self, id: ProbesId) {
        if let Some(slot) = self.sets.get_mut(id.0)
            && slot.take().is_some()
        {
            self.dirty = true;
        }
    }

    pub(crate) fn stats(&self) -> ProbeStats {
        let mut stats = ProbeStats { relights: self.relights, uploads: self.uploads, ..ProbeStats::default() };
        for s in self.sets.iter().flatten() {
            stats.sets += 1;
            stats.probes += s.set.probes.len();
            stats.surfels += s.set.surfels.len();
            stats.bytes += s.set.bytes() + s.light.as_ref().map_or(0, |l| l.len() * size_of::<Cube>());
        }
        if self.gpu.as_ref().is_some_and(|g| g.full) {
            stats.volume_bytes = VOLUME.iter().product::<u32>() as usize * SLABS as usize * 8;
        }
        stats
    }

    /// Bring the probes up to date with `lighting` (whose open sky's harmonics are `sky`) and
    /// the volume with the camera at `eye`, if it is read (`enabled`, at `High`).
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        lighting: &Lighting,
        sky: &[[f32; 4]; 9],
        eye: [f32; 3],
        enabled: bool,
    ) {
        let Some(full) = self.gpu.as_ref().map(|g| g.full) else { return };
        let on = enabled && full && self.sets.iter().any(Option::is_some);
        if on {
            let key = Key::of(lighting);
            if !self.key.is_some_and(|k| k.close(&key)) {
                self.key = Some(key);
                for s in self.sets.iter_mut().flatten() {
                    s.light = None;
                }
            }
            let mut relit = false;
            let mut context = None;
            for s in self.sets.iter_mut().flatten().filter(|s| s.light.is_none()) {
                let context = context.get_or_insert_with(|| Relight::new(lighting, sky));
                s.light = Some(context.probes(&s.set));
                relit = true;
            }
            if relit {
                self.relights += 1;
                self.dirty = true;
            }
            let origin = self.place(eye);
            if self.origin != Some(origin) {
                self.origin = Some(origin);
                self.dirty = true;
            }
            if self.dirty {
                self.dirty = false;
                self.uploads += 1;
                upload(queue, self.gpu.as_ref().expect("checked above"), &self.sets, origin);
            }
        }
        let origin = self.origin.unwrap_or([0; 3]);
        let uniform = Uniform {
            origin: [origin[0] as f32 * SPACING, origin[1] as f32 * SPACING, origin[2] as f32 * SPACING, 1.0 / SPACING],
            size: [VOLUME[0] as f32, VOLUME[1] as f32, VOLUME[2] as f32, if on { 1.0 } else { 0.0 }],
        };
        let gpu = self.gpu.as_mut().expect("checked above");
        if gpu.last != Some(uniform) {
            uploads::write_buffer(queue, &gpu.uniform, 0, bytemuck::bytes_of(&uniform));
            gpu.last = Some(uniform);
        }
    }

    /// The volume's lowest cell for the camera at `eye`: where it is if the camera is still
    /// near its centre, else centred on it; upright, over the probes round the camera.
    fn place(&self, eye: [f32; 3]) -> [i32; 3] {
        let at = ProbeSet::cell_of(eye);
        let half = VOLUME.map(|n| n as i32 / 2);
        let reach = (RECENTRE / SPACING) as i32;
        let mut origin = match self.origin {
            Some(o) if (0..3).step_by(2).all(|k| (at[k] - (o[k] + half[k])).abs() <= reach) => o,
            _ => [at[0] - half[0], 0, at[2] - half[2]],
        };
        // Upright: the probes the volume covers across, the camera's height within them.
        let (mut lo, mut hi) = (i32::MAX, i32::MIN);
        for s in self.sets.iter().flatten() {
            let (a, b) = s.bounds;
            let across = |k: usize| b[k] >= origin[k] && a[k] < origin[k] + VOLUME[k] as i32;
            if across(0) && across(2) {
                lo = lo.min(a[1]);
                hi = hi.max(b[1]);
            }
        }
        let tall = VOLUME[1] as i32;
        let want = if lo > hi { at[1] - tall / 3 } else { (at[1] - tall / 3).clamp(lo, (hi - tall + 1).max(lo)) };
        // Moved upright only when the camera leaves the middle of it, as across.
        if self.origin.is_none_or(|o| o[0] != origin[0] || o[2] != origin[2] || (want - o[1]).abs() > reach / 2) {
            origin[1] = want;
        }
        origin
    }
}

/// What relighting probes for one lighting needs, worked out once.
struct Relight {
    sun: [f32; 3],
    /// The sun's irradiance / π.
    sun_light: [f32; 3],
    sky: [[f32; 4]; 9],
    /// How much each sun bin stands for the sun.
    bins: [f32; SUN_BINS],
    rays: [[f32; 3]; RAYS],
    /// The open sky's mean radiance over each ray's share of the sphere ([`sky_shares`]).
    sky_rays: [[f32; 3]; RAYS],
    /// The share of their light the lamps give ([`Lighting::lamps`]).
    lamps: f32,
}

impl Relight {
    fn new(lighting: &Lighting, sky: &[[f32; 4]; 9]) -> Relight {
        let sun = integra_math::vec::normalize_or_zero(lighting.sun.direction);
        let sun_light = lighting.sun.color.map(|c| c * lighting.sun.intensity / PI);
        // The sun's visibility is read off the bins nearest it, weighted by closeness (a bin is
        // about a radian across), so it changes smoothly as the sun moves.
        let mut bins = [0.0; SUN_BINS];
        if sun[1] > 0.0 {
            for (w, b) in bins.iter_mut().zip(sun_bins()) {
                let d = b[0] * sun[0] + b[1] * sun[1] + b[2] * sun[2];
                *w = (24.0 * (d - 1.0)).exp();
            }
            let total: f32 = bins.iter().sum();
            bins.iter_mut().for_each(|w| *w /= total);
        }
        let rays = ray_directions();
        let sky_rays = sky_shares(lighting, &rays);
        Relight { sun, sun_light, sky: *sky, bins, rays, sky_rays, lamps: lighting.lamps.clamp(0.0, 1.0) }
    }

    /// The open sky's diffuse light on a surface facing `n` (common.wgsl `sh_irradiance`).
    fn sky_on(&self, n: [f32; 3]) -> [f32; 3] {
        let c = &self.sky;
        let [x, y, z] = n;
        let basis = [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y];
        std::array::from_fn(|k| (0..9).map(|i| c[i][k] * basis[i]).sum::<f32>().max(0.0))
    }

    /// The light a surfel sends out (radiance, linear RGB).
    fn surfel(&self, s: &Surfel) -> [f32; 3] {
        let facing = (s.normal[0] * self.sun[0] + s.normal[1] * self.sun[1] + s.normal[2] * self.sun[2]).max(0.0);
        let seen: f32 = (0..SUN_BINS).filter(|k| s.sun >> k & 1 == 1).map(|k| self.bins[k]).sum();
        let sky = self.sky_on(s.normal);
        std::array::from_fn(|k| {
            s.albedo[k] * (self.sun_light[k] * facing * seen + sky[k] * s.open + s.lamp[k] * self.lamps + s.always[k])
        })
    }

    /// Every probe of `set`'s light less the open sky's: each ray that meets a surface puts that
    /// surface's light in place of the sky's share it hides, on each side of the probe's cube it
    /// falls on. A surface's light is what the sun, the sky and the lamps give it, and,
    /// [`BOUNCES`] times over, what the probe in front of it gathers from the surfaces round it.
    /// Each shows its [`Surfel::fill`] of the sky besides.
    fn probes(&self, set: &ProbeSet) -> Vec<Cube> {
        let direct: Vec<[f32; 3]> = set.surfels.iter().map(|s| self.surfel(s)).collect();
        let mut light = direct.clone();
        for _ in 0..BOUNCES {
            let gathered: Vec<Cube> = set.probes.iter().map(|p| self.project(p, &light, None)).collect();
            for ((l, s), d) in light.iter_mut().zip(&set.surfels).zip(&direct) {
                let Some(cube) = gathered.get(s.probe as usize) else { continue };
                let on = cube.at(s.normal);
                *l = std::array::from_fn(|k| d[k] + s.albedo[k] * on[k]);
            }
        }
        set.probes.iter().map(|p| self.project(p, &light, Some(&set.surfels))).collect()
    }

    /// A probe's rays as a cube: each ray that meets a surface puts in that surface's `light` on
    /// each side facing it, by the cosine (a ray's share of the sphere, divided by π, as
    /// `sky_harmonics` gives light); each that meets the sky nothing. As `seen` (the surfaces'
    /// own), less the open sky's share each hides, and each surface's fill of it put in.
    fn project(&self, p: &Probe, light: &[[f32; 3]], seen: Option<&[Surfel]>) -> Cube {
        let share = 4.0 / RAYS as f32;
        let mut cube = Cube::default();
        for (i, &r) in p.rays.iter().enumerate() {
            let Some(light) = light.get(r as usize) else { continue };
            let less = seen.map_or(0.0, |s| 1.0 - s[r as usize].fill);
            let d: [f32; 3] = std::array::from_fn(|k| (light[k] - self.sky_rays[i][k] * less) * share);
            for (side, axis) in cube.0.iter_mut().zip(Cube::AXES) {
                let facing = integra_math::vec::dot(axis, self.rays[i]);
                if facing > 0.0 {
                    (0..3).for_each(|k| side[k] += d[k] * facing);
                }
            }
        }
        cube
    }
}

/// Directions the open sky is sampled in for [`sky_shares`], spread evenly over the sphere: many
/// to each ray, so a bright patch of sky (the glow round the sun) is averaged over the share it
/// falls in rather than met or missed by one ray.
const SKY_SAMPLES: usize = 2048;

/// The open sky's mean radiance over each of `rays`' shares of the sphere (the directions nearer
/// it than any other ray). What a probe loses where a surface hides a ray's share of the sky: a
/// single sample along the ray would make the share as bright as the sky is just there, and the
/// glow round the sun, many times the rest of the sky, would be lost whole with one ray and
/// darken every surface the probe lights far below what the sky gives.
fn sky_shares(lighting: &Lighting, rays: &[[f32; 3]; RAYS]) -> [[f32; 3]; RAYS] {
    let mut sum = [[0.0f32; 3]; RAYS];
    let mut count = [0u32; RAYS];
    for d in spiral::<SKY_SAMPLES>(false) {
        let nearest = (0..RAYS)
            .max_by(|&a, &b| integra_math::vec::dot(rays[a], d).total_cmp(&integra_math::vec::dot(rays[b], d)))
            .expect("rays");
        let l = sky_radiance(lighting, d);
        (0..3).for_each(|k| sum[nearest][k] += l[k]);
        count[nearest] += 1;
    }
    std::array::from_fn(|i| sum[i].map(|c| c / count[i].max(1) as f32))
}

/// IEEE half from a float in the range light takes (no NaNs; overflow saturates).
fn half(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x7f_ffff;
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let m = (mantissa | 0x80_0000) >> (1 - exponent);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    if exponent >= 31 {
        return sign | 0x7bff;
    }
    let rounded = ((exponent as u32) << 10 | mantissa >> 13) + ((mantissa >> 12) & 1);
    sign | rounded.min(0x7bff) as u16
}

/// Write the probes in the volume whose lowest cell is `origin` into the GPU's texture: a cell's
/// cube, its sides' values in order, four to a texel, in [`SLABS`] texels, each in its own slab.
fn upload(queue: &wgpu::Queue, gpu: &Gpu, sets: &[Option<Stored>], origin: [i32; 3]) {
    let [nx, ny, nz] = VOLUME.map(|n| n as i32);
    let slabs = SLABS as usize;
    let mut data = vec![0u16; (nx * ny * nz) as usize * slabs * 4];
    let index = |c: [i32; 3]| {
        let l = [c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]];
        (l[0] >= 0 && l[1] >= 0 && l[2] >= 0 && l[0] < nx && l[1] < ny && l[2] < nz)
            .then(|| (((l[2] * ny + l[1]) * nx) as usize * slabs, l[0] as usize))
    };
    let mut put = |(row, x): (usize, usize), cube: &Cube| {
        let values = cube.0.as_flattened();
        for (t, texel) in values.chunks(4).enumerate() {
            let at = (row + t * nx as usize + x) * 4;
            for (k, &v) in texel.iter().enumerate() {
                data[at + k] = half(v);
            }
        }
    };
    for s in sets.iter().flatten() {
        let Some(light) = &s.light else { continue };
        let (a, b) = s.bounds;
        if (0..3).any(|k| b[k] < origin[k] || a[k] >= origin[k] + VOLUME[k] as i32) {
            continue;
        }
        for (p, cube) in s.set.probes.iter().zip(light) {
            if let Some(at) = index(p.cell) {
                put(at, cube);
            }
        }
        for &(cell, probe) in &s.set.fills {
            if let (Some(at), Some(cube)) = (index(cell), light.get(probe as usize)) {
                put(at, cube);
            }
        }
    }
    uploads::write_texture(
        queue,
        wgpu::TexelCopyTextureInfo {
            texture: &gpu.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(VOLUME[0] * SLABS * 8),
            rows_per_image: Some(VOLUME[1]),
        },
        wgpu::Extent3d { width: VOLUME[0] * SLABS, height: VOLUME[1], depth_or_array_layers: VOLUME[2] },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_round_trip_what_light_takes() {
        let back = |h: u16| {
            let e = ((h >> 10) & 0x1f) as i32;
            let m = (h & 0x3ff) as f32;
            let v = if e == 0 { m / 1024.0 * 2f32.powi(-14) } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) };
            if h & 0x8000 != 0 { -v } else { v }
        };
        for v in [0.0, 1.0, -0.5, 0.0123, 3.75, 1000.0, -2.0e-5] {
            let r = back(half(v));
            assert!((r - v).abs() <= v.abs() * 1e-3 + 1e-7, "{v} came back {r}");
        }
        assert_eq!(half(1.0e6), 0x7bff);
    }

    #[test]
    fn directions_cover_their_sphere_evenly() {
        let rays = ray_directions();
        let mean = (0..3).map(|k| rays.iter().map(|d| d[k]).sum::<f32>() / RAYS as f32).collect::<Vec<_>>();
        assert!(mean.iter().all(|m| m.abs() < 0.05), "rays lean: {mean:?}");
        assert!(sun_bins().iter().all(|d| d[1] > 0.0));
        for d in rays.iter().chain(&sun_bins()) {
            assert!(((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) - 1.0).abs() < 1e-5);
        }
    }

    fn lighting() -> Lighting {
        Lighting::default()
    }

    fn sky(l: &Lighting) -> [[f32; 4]; 9] {
        crate::lighting::sky_harmonics(l)
    }

    #[test]
    fn a_probe_seeing_only_sky_changes_nothing() {
        let l = lighting();
        let set = ProbeSet {
            surfels: Vec::new(),
            probes: vec![Probe { cell: [0; 3], rays: [SKY; RAYS] }],
            fills: Vec::new(),
        };
        let light = Relight::new(&l, &sky(&l)).probes(&set);
        assert_eq!(light, vec![Cube::default()]);
    }

    #[test]
    fn a_probe_under_a_dark_roof_loses_light_from_above_and_a_sunlit_floor_gives_it_back_from_below() {
        let l = lighting();
        let relight = Relight::new(&l, &sky(&l));
        let rays = ray_directions();
        let roof = Surfel {
            albedo: [0.05; 3],
            normal: [0.0, -1.0, 0.0],
            open: 0.0,
            sun: 0,
            lamp: [0.0; 3],
            always: [0.0; 3],
            probe: Surfel::ALONE,
            fill: 0.0,
        };
        let floor = Surfel { albedo: [0.8, 0.6, 0.4], normal: [0.0, 1.0, 0.0], open: 1.0, sun: u32::MAX, ..roof };
        let set = ProbeSet {
            surfels: vec![roof, floor],
            probes: vec![Probe { cell: [0; 3], rays: std::array::from_fn(|i| if rays[i][1] > 0.0 { 0 } else { 1 }) }],
            fills: Vec::new(),
        };
        let h = relight.probes(&set)[0];
        // Less light falls on what faces up, and warm light on what faces down.
        assert!(h.0[2].iter().all(|&c| c < 0.0), "{h:?}");
        let up = |k: usize| h.0[3][k];
        assert!(up(0) > 0.0 && up(0) > up(2), "{h:?}");
    }

    #[test]
    fn light_let_into_a_closed_room_is_thrown_round_it_by_its_walls() {
        let l = lighting();
        let relight = Relight::new(&l, &sky(&l));
        let rays = ray_directions();
        // A probe in a room: walls, floor and ceiling all round it, none open to the sky, but
        // for a patch of floor the sun falls on through a doorway.
        let room = |probe| {
            let ceiling = Surfel {
                albedo: [0.6; 3],
                normal: [0.0, -1.0, 0.0],
                open: 0.0,
                sun: 0,
                lamp: [0.0; 3],
                always: [0.0; 3],
                probe,
                fill: 0.0,
            };
            let floor = Surfel { normal: [0.0, 1.0, 0.0], ..ceiling };
            let patch = Surfel { sun: u32::MAX, ..floor };
            let down = (0..RAYS).min_by(|&a, &b| rays[a][1].total_cmp(&rays[b][1])).expect("rays");
            let rays = std::array::from_fn(|i| {
                if i == down {
                    2
                } else if rays[i][1] > 0.0 {
                    0
                } else {
                    1
                }
            });
            ProbeSet {
                surfels: vec![ceiling, floor, patch],
                probes: vec![Probe { cell: [0; 3], rays }],
                fills: Vec::new(),
            }
        };
        // The light on a surface facing `y` (up or down), the open sky's on it put back.
        let total = |set: &ProbeSet, y: f32| {
            let h = relight.probes(set)[0];
            let open = relight.sky_on([0.0, y, 0.0]);
            let h = h.at([0.0, y, 0.0]);
            (0..3).map(|k| open[k] + h[k]).sum::<f32>().max(0.0)
        };
        let (once, thrown) = (room(Surfel::ALONE), room(0));
        let (down, up) = (total(&once, -1.0), total(&once, 1.0));
        assert!(down > 0.0, "the sunlit patch gives the room some light: {down}");
        assert!(up < down * 0.05, "with one bounce, the dark ceiling gives none down: {up} against {down}");
        let (down_thrown, up_thrown) = (total(&thrown, -1.0), total(&thrown, 1.0));
        assert!(up_thrown > down * 0.15, "the ceiling throws the patch's light back down: {up_thrown} against {down}");
        assert!(down_thrown > down && down_thrown < down * 3.0, "{down_thrown} against {down}");
    }

    #[test]
    fn a_room_s_fill_shows_its_share_of_the_sky_and_is_not_thrown_on() {
        let l = lighting();
        let relight = Relight::new(&l, &sky(&l));
        // A probe in a black room, every ray on one of its walls, which face it.
        let rays = ray_directions();
        let walls: Vec<Surfel> = rays
            .iter()
            .map(|d| Surfel {
                albedo: [0.5; 3],
                normal: d.map(|v| -v),
                open: 0.0,
                sun: 0,
                lamp: [0.0; 3],
                always: [0.0; 3],
                probe: 0,
                fill: 0.4,
            })
            .collect();
        let set = ProbeSet {
            surfels: walls,
            probes: vec![Probe { cell: [0; 3], rays: std::array::from_fn(|i| i as u16) }],
            fills: Vec::new(),
        };
        let h = relight.probes(&set)[0];
        // Facing up: the open sky's light put back, as a share of it.
        let open = relight.sky_on([0.0, 1.0, 0.0]);
        let h = h.at([0.0, 1.0, 0.0]);
        let shown: f32 = (0..3).map(|k| open[k] + h[k]).sum::<f32>() / open.iter().sum::<f32>();
        assert!((shown - 0.4).abs() < 0.1, "the room shows its fill of the sky: {shown}");
    }

    #[test]
    fn a_probe_that_loses_the_glow_round_the_sun_keeps_the_rest_of_the_sky() {
        // A low sun in a hazy air, straight along one of the rays, that ray hidden by a dark
        // eave, every other ray open: the probe loses that ray's share of the sky, glow and all,
        // and no more.
        use crate::atmosphere::{Atmosphere, Bearing, Daytime, Outdoors};
        use crate::lighting::{Clouds, Fog, Grade};
        let rays = ray_directions();
        let toward = (0..RAYS).filter(|&i| rays[i][1] > 0.2).min_by(|&a, &b| rays[a][1].total_cmp(&rays[b][1])).expect("a ray");
        let l = Lighting::outdoors(&Outdoors {
            time: Daytime::sun_at(Bearing::of(rays[toward])),
            atmosphere: Atmosphere { turbidity: 2.0, ..Atmosphere::CLEAR },
            clouds: Clouds::NONE,
            fog: Fog { haze: 0.0015, ..Fog::NONE },
            grade: Grade::default(),
        });
        let relight = Relight::new(&l, &sky(&l));
        let eave = Surfel {
            albedo: [0.1; 3],
            normal: rays[toward].map(|v| -v),
            open: 0.0,
            sun: 0,
            lamp: [0.0; 3],
            always: [0.0; 3],
            probe: Surfel::ALONE,
            fill: 0.0,
        };
        let set = ProbeSet {
            surfels: vec![eave],
            probes: vec![Probe { cell: [0; 3], rays: std::array::from_fn(|i| if i == toward { 0 } else { SKY }) }],
            fills: Vec::new(),
        };
        let cube = relight.probes(&set)[0];
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for n in Cube::AXES {
            let open = luma(relight.sky_on(n));
            let left = luma(std::array::from_fn(|k| relight.sky_on(n)[k] + cube.at(n)[k]));
            // The glow is most of the light on the side facing it, but one ray's share of it
            // is all that is lost.
            assert!(left > open * 0.3, "facing {n:?}: {left} of the open sky's {open} left");
            if integra_math::vec::dot(n, rays[toward]) <= 0.0 {
                assert_eq!(cube.at(n), [0.0; 3], "facing {n:?}, away from the eave, nothing is lost");
            }
        }
    }

    #[test]
    fn small_changes_of_light_are_not_relit() {
        let a = Key::of(&lighting());
        let mut moved = lighting();
        moved.sun.direction[0] += 0.001;
        assert!(a.close(&Key::of(&moved)));
        moved.sun.direction[0] += 0.1;
        assert!(!a.close(&Key::of(&moved)));
    }
}
