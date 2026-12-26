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
//! sun falls on. A light that changes little by little (weather coming) is taken a set or a few a
//! frame ([`RELIT`]), the ones lit longest ago first; one that jumps (another place, a cut) is
//! taken at once.
//!
//! The probes near the camera are in a 3D volume of the lattice ([`VOLUME`] cells, moved with
//! hysteresis), and every lit surface at [`Tier::High`](crate::Tier::High) reads it
//! (indirect.wgsl `probe_at`): its diffuse sky light and its sky reflections, faded out at the
//! volume's edges. A cell keeps its place in the texture, which goes round across and along
//! (`turned`), so where the camera walks only the cells it comes to are written, and of a set lit
//! again only that set's.
//!
//! Cells a caller leaves out read as open sky; cells inside solids and under the ground take a
//! neighbour's light ([`ProbeSet::fills`]). Between two cells a wall may stand
//! ([`ProbeSet::walls`]): a surface takes the light of the one on its own side of it and none of
//! the other's, so a room does not glow with the noon outside where its walls are thinner than
//! the lattice is wide (interpolating blindly, half of the light by a wall is from behind it). At
//! `Fallback`, and
//! with [`Settings::probes`](crate::Settings::probes) off, nothing is read:
//! surfaces keep their own baked occlusion.

use std::f32::consts::PI;
use std::ops::Range;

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
/// Probes lit again a frame while the light changes little by little, at least a set.
const RELIT: usize = 512;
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
        // (The engine's own sine, for what is baked with these to be the same on every target.)
        let (sin, cos) = integra_math::elementary::sin_cos(golden * i as f32);
        [r * cos, y, r * sin]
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
    /// What stands between cells.
    pub walls: Vec<Walls>,
}

/// What stands between a cell's probe and those of the next cells along +x, +y and +z: where on
/// the way to each, in [`Walls::STEPS`] steps of [`SPACING`], or 0 where nothing does. Of two sets
/// that know walls of one cell, no two know the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walls {
    pub cell: [i32; 3],
    pub at: [u8; 3],
}

impl Walls {
    /// Steps from a cell to the next: the last is the next cell's probe itself.
    pub const STEPS: u8 = 127;

    /// The step a share `way` of the way to the next cell is, 0..1.
    pub fn step(way: f32) -> u8 {
        (way * f32::from(Walls::STEPS)).round().clamp(1.0, f32::from(Walls::STEPS)) as u8
    }

    /// The volume's word for it: 7 bits an axis, +x lowest.
    fn word(&self) -> u32 {
        (0..3).map(|k| u32::from(self.at[k].min(Walls::STEPS)) << (7 * k)).sum()
    }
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
            + self.walls.len() * size_of::<Walls>()
    }

    /// The box round its probes, fills and walls.
    fn bounds(&self) -> Cells {
        let mut b = Cells { lo: [i32::MAX; 3], hi: [i32::MIN; 3] };
        let cells = self.probes.iter().map(|p| p.cell).chain(self.fills.iter().map(|f| f.0));
        for c in cells.chain(self.walls.iter().map(|w| w.cell)) {
            for k in 0..3 {
                b.lo[k] = b.lo[k].min(c[k]);
                b.hi[k] = b.hi[k].max(c[k] + 1);
            }
        }
        b
    }
}

/// A box of lattice cells, from `lo` up to and without `hi`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cells {
    lo: [i32; 3],
    hi: [i32; 3],
}

impl Cells {
    /// The volume's, its lowest cell `origin`.
    fn volume(origin: [i32; 3]) -> Cells {
        Cells { lo: origin, hi: std::array::from_fn(|k| origin[k] + VOLUME[k] as i32) }
    }

    /// What both hold, if they hold any cell together.
    fn both(&self, other: &Cells) -> Option<Cells> {
        let b = Cells {
            lo: std::array::from_fn(|k| self.lo[k].max(other.lo[k])),
            hi: std::array::from_fn(|k| self.hi[k].min(other.hi[k])),
        };
        (0..3).all(|k| b.lo[k] < b.hi[k]).then_some(b)
    }

    fn holds(&self, c: [i32; 3]) -> bool {
        (0..3).all(|k| c[k] >= self.lo[k] && c[k] < self.hi[k])
    }

    fn count(&self) -> usize {
        (0..3).map(|k| (self.hi[k] - self.lo[k]) as usize).product()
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
    /// Its light on a surface facing unit `n` (common.wgsl `ambient_light`).
    pub(crate) fn at(&self, n: [f32; 3]) -> [f32; 3] {
        let c = &self.0;
        let side = |k: usize| if n[k] >= 0.0 { c[2 * k] } else { c[2 * k + 1] };
        std::array::from_fn(|i| (0..3).map(|k| n[k] * n[k] * side(k)[i]).sum())
    }
}

/// Texels a cell of the volume takes: the cube's eighteen values and its [`Walls`] in two more,
/// four to a texel, each texel in a slab of its own beside the others along x (indirect.wgsl
/// `PROBE_SLABS`).
const SLABS: u32 = 5;
/// A slab's width: the volume's cells across and the first column again, for what is filtered
/// between the last and the first (the volume goes round: `turned`).
const COLUMNS: u32 = VOLUME[0] + 1;

struct Stored {
    set: ProbeSet,
    /// Per probe, its light less the open sky's; none until lit.
    light: Vec<Cube>,
    /// Which light it was lit for ([`Indirect::round`]), 0 until lit.
    lit: u64,
    bounds: Cells,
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

    /// Whether lighting at `other` follows on from this one: the sun a few degrees on at most, no
    /// colour gone by a third. Else it is another place or hour, which must not fade in.
    fn follows(&self, other: &Key) -> bool {
        let dot = (0..3).map(|k| self.sun[k] * other.sun[k]).sum::<f32>();
        let near = |a: [f32; 3], b: [f32; 3]| {
            let scale = a.iter().chain(&b).fold(1e-3f32, |m, v| m.max(v.abs()));
            (0..3).all(|k| (a[k] - b[k]).abs() <= scale * 0.33)
        };
        dot > 0.996
            && near(self.sun_light, other.sun_light)
            && (0..3).all(|k| near(self.sky[k], other.sky[k]))
            && (self.lamps - other.lamps).abs() < 0.33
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
    /// xyz: which cell of the texture cell (0, 0, 0) is.
    turned: [f32; 4],
}

/// The volume on the GPU, at `High`.
pub(crate) struct Gpu {
    /// The whole volume (probes on), or a one-cell stand-in that keeps `High`'s bindings and
    /// holds nothing (probes off: `Settings::probes`).
    full: bool,
    /// Its cells' [`SLABS`] side by side along x, [`COLUMNS`] each.
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    last: Option<Uniform>,
}

impl Gpu {
    fn new(device: &wgpu::Device, full: bool) -> Gpu {
        let [x, y, z] = if full { [COLUMNS, VOLUME[1], VOLUME[2]] } else { [1; 3] };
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
            // Across, a slab's last column does it.
            address_mode_w: wgpu::AddressMode::Repeat,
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
    /// The light the sets are lit for, and which it is: they count from 1.
    lighting: Option<(Key, Relight)>,
    round: u64,
    /// The volume's lowest cell, and the cells whose light in it is out of date.
    origin: Option<[i32; 3]>,
    stale: Vec<Cells>,
    pub(crate) gpu: Option<Gpu>,
    relights: u64,
    uploads: u64,
}

impl Indirect {
    /// At `high`, the volume itself where the probes are `on`, else its stand-in.
    pub(crate) fn new(device: &wgpu::Device, high: bool, on: bool) -> Indirect {
        Indirect {
            sets: Vec::new(),
            lighting: None,
            round: 0,
            origin: None,
            stale: Vec::new(),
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
        }
    }

    /// Take over the probes of `lost` (a renderer's whose device is gone), as they were lit:
    /// written into this one's volume when it is next read (`keep.rs`).
    pub(crate) fn take_over(&mut self, lost: Indirect) {
        assert!(self.sets.is_empty(), "probes are taken over by a renderer that holds none");
        (self.sets, self.lighting, self.round) = (lost.sets, lost.lighting, lost.round);
        (self.relights, self.uploads) = (lost.relights, lost.uploads);
        self.origin = None;
    }

    pub(crate) fn add(&mut self, set: ProbeSet) -> ProbesId {
        let bounds = set.bounds();
        self.sets.push(Some(Stored { set, light: Vec::new(), lit: 0, bounds }));
        ProbesId(self.sets.len() - 1)
    }

    pub(crate) fn remove(&mut self, id: ProbesId) {
        if let Some(gone) = self.sets.get_mut(id.0).and_then(Option::take)
            && gone.lit > 0
        {
            self.stale.push(gone.bounds);
        }
    }

    pub(crate) fn stats(&self) -> ProbeStats {
        let mut stats = ProbeStats { relights: self.relights, uploads: self.uploads, ..ProbeStats::default() };
        for s in self.sets.iter().flatten() {
            stats.sets += 1;
            stats.probes += s.set.probes.len();
            stats.surfels += s.set.surfels.len();
            stats.bytes += s.set.bytes() + s.light.len() * size_of::<Cube>();
        }
        if self.gpu.as_ref().is_some_and(|g| g.full) {
            stats.volume_bytes = volume_bytes();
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
            self.relight(lighting, sky);
            let origin = self.place(eye);
            self.move_to(origin);
            let stale = self.take_stale(origin);
            self.uploads += u64::from(!stale.is_empty());
            let texture = &self.gpu.as_ref().expect("checked above").texture;
            for part in stale {
                write(queue, texture, &texels(&self.sets, origin, &part), &part);
            }
        }
        let origin = self.origin.unwrap_or([0; 3]);
        let turned = turned(origin);
        let uniform = Uniform {
            origin: [origin[0] as f32 * SPACING, origin[1] as f32 * SPACING, origin[2] as f32 * SPACING, 1.0 / SPACING],
            size: [VOLUME[0] as f32, VOLUME[1] as f32, VOLUME[2] as f32, if on { 1.0 } else { 0.0 }],
            turned: [turned[0] as f32, 0.0, turned[1] as f32, 0.0],
        };
        let gpu = self.gpu.as_mut().expect("checked above");
        if gpu.last != Some(uniform) {
            uploads::write_buffer(queue, &gpu.uniform, 0, bytemuck::bytes_of(&uniform));
            gpu.last = Some(uniform);
        }
    }

    /// Light the sets that are not, and those lit for another light: all of them where it jumped,
    /// else some ([`RELIT`]).
    fn relight(&mut self, lighting: &Lighting, sky: &[[f32; 4]; 9]) {
        let key = Key::of(lighting);
        let mut at_once = false;
        if !self.lighting.as_ref().is_some_and(|(lit, _)| lit.close(&key)) {
            at_once = !self.lighting.as_ref().is_some_and(|(lit, _)| lit.follows(&key));
            self.lighting = Some((key, Relight::new(lighting, sky)));
            self.round += 1;
        }
        let round = self.round;
        let mut old: Vec<&mut Stored> = self.sets.iter_mut().flatten().filter(|s| s.lit < round).collect();
        if old.is_empty() {
            return;
        }
        old.sort_by_key(|s| s.lit);
        let (_, light) = self.lighting.as_ref().expect("set above");
        let mut lit = 0;
        for s in old {
            if s.lit > 0 && lit >= RELIT && !at_once {
                break;
            }
            if s.lit > 0 {
                lit += s.set.probes.len();
            }
            s.light = light.probes(&s.set);
            s.lit = round;
            self.stale.push(s.bounds);
        }
        self.relights += 1;
    }

    /// The volume's lowest cell is `origin` now: the cells it comes to are out of date.
    fn move_to(&mut self, origin: [i32; 3]) {
        let old = self.origin.replace(origin);
        if old == Some(origin) {
            return;
        }
        let (now, before) = (Cells::volume(origin), old.map(Cells::volume));
        // Upright it does not go round: it is moved seldom, and stays as it is while it is not.
        let Some(kept) = before.and_then(|b| now.both(&b)).filter(|_| old.is_some_and(|o| o[1] == origin[1])) else {
            self.stale = vec![now];
            return;
        };
        for k in [0, 2] {
            // Along one axis what is come to, whole; along the other, only where that left some.
            for (lo, hi) in [(now.lo[k], kept.lo[k]), (kept.hi[k], now.hi[k])] {
                if lo < hi {
                    let mut come = if k == 0 { now } else { kept };
                    (come.lo[k], come.hi[k]) = (lo, hi);
                    self.stale.push(come);
                }
            }
        }
    }

    /// The boxes of the texture that are out of date, the volume's lowest cell being `origin`: they
    /// are not after this.
    fn take_stale(&mut self, origin: [i32; 3]) -> Vec<Part> {
        let volume = Cells::volume(origin);
        let mut stale: Vec<Cells> = self.stale.drain(..).filter_map(|b| b.both(&volume)).collect();
        if stale.iter().map(Cells::count).sum::<usize>() >= volume.count() {
            stale = vec![volume];
        }
        stale.iter().flat_map(|cells| parts(origin, cells)).collect()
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
            let across = |k: usize| s.bounds.hi[k] > origin[k] && s.bounds.lo[k] < origin[k] + VOLUME[k] as i32;
            if across(0) && across(2) {
                lo = lo.min(s.bounds.lo[1]);
                hi = hi.max(s.bounds.hi[1] - 1);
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

/// The diffuse light the open sky of harmonics `sky` gives a surface facing `n` (common.wgsl
/// `sh_irradiance`, without lightning).
pub(crate) fn open_sky(sky: &[[f32; 4]; 9], n: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = n;
    let basis = [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y];
    std::array::from_fn(|k| (0..9).map(|i| sky[i][k] * basis[i]).sum::<f32>().max(0.0))
}

/// What relighting probes for one lighting needs, worked out once.
struct Relight {
    sun: [f32; 3],
    /// The sun's irradiance / π.
    sun_light: [f32; 3],
    sky: [[f32; 4]; 9],
    /// How much each sun bin stands for the sun.
    bins: [f32; SUN_BINS],
    /// The sides of a probe's cube each ray's light falls on, one an axis, and by what cosine.
    falls: [[(usize, f32); 3]; RAYS],
    /// The open sky's mean radiance over each ray's share of the sphere ([`sky_shares`]).
    sky_rays: [[f32; 4]; RAYS],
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
        let sky_rays = sky_shares(lighting, &rays).map(|[r, g, b]| [r, g, b, 0.0]);
        let falls = rays.map(|d| std::array::from_fn(|k| (2 * k + usize::from(d[k] < 0.0), d[k].abs())));
        Relight { sun, sun_light, sky: *sky, bins, falls, sky_rays, lamps: lighting.lamps.clamp(0.0, 1.0) }
    }

    /// The open sky's diffuse light on a surface facing `n`.
    fn sky_on(&self, n: [f32; 3]) -> [f32; 3] {
        open_sky(&self.sky, n)
    }

    /// The light a surfel sends out (radiance, linear RGB and nothing).
    fn surfel(&self, s: &Surfel) -> [f32; 4] {
        let facing = (s.normal[0] * self.sun[0] + s.normal[1] * self.sun[1] + s.normal[2] * self.sun[2]).max(0.0);
        let seen: f32 = (0..SUN_BINS).filter(|k| s.sun >> k & 1 == 1).map(|k| self.bins[k]).sum();
        let sky = self.sky_on(s.normal);
        let [r, g, b] = std::array::from_fn(|k| {
            s.albedo[k] * (self.sun_light[k] * facing * seen + sky[k] * s.open + s.lamp[k] * self.lamps + s.always[k])
        });
        [r, g, b, 0.0]
    }

    /// Every probe of `set`'s light less the open sky's: each ray that meets a surface puts that
    /// surface's light in place of the sky's share it hides, on each side of the probe's cube it
    /// falls on. A surface's light is what the sun, the sky and the lamps give it, and,
    /// [`BOUNCES`] times over, what the probe in front of it gathers from the surfaces round it.
    /// Each shows its [`Surfel::fill`] of the sky besides.
    fn probes(&self, set: &ProbeSet) -> Vec<Cube> {
        let direct: Vec<[f32; 4]> = set.surfels.iter().map(|s| self.surfel(s)).collect();
        let mut light = direct.clone();
        for _ in 0..BOUNCES {
            let gathered: Vec<Cube> = set.probes.iter().map(|p| self.project(p, &light, None)).collect();
            for ((l, s), d) in light.iter_mut().zip(&set.surfels).zip(&direct) {
                let Some(cube) = gathered.get(s.probe as usize) else { continue };
                let on = cube.at(s.normal);
                (0..3).for_each(|k| l[k] = d[k] + s.albedo[k] * on[k]);
            }
        }
        set.probes.iter().map(|p| self.project(p, &light, Some(&set.surfels))).collect()
    }

    /// A probe's rays as a cube: each ray that meets a surface puts in that surface's `light` on
    /// each side facing it, by the cosine (a ray's share of the sphere, divided by π, as
    /// `sky_harmonics` gives light); each that meets the sky nothing. As `seen` (the surfaces'
    /// own), less the open sky's share each hides, and each surface's fill of it put in.
    fn project(&self, p: &Probe, light: &[[f32; 4]], seen: Option<&[Surfel]>) -> Cube {
        let share = 4.0 / RAYS as f32;
        let mut cube = [[0.0f32; 4]; 6];
        for (i, &r) in p.rays.iter().enumerate() {
            let Some(light) = light.get(r as usize) else { continue };
            let less = seen.map_or(0.0, |s| 1.0 - s[r as usize].fill);
            let d: [f32; 4] = std::array::from_fn(|k| (light[k] - self.sky_rays[i][k] * less) * share);
            for (side, facing) in self.falls[i] {
                (0..4).for_each(|k| cube[side][k] += d[k] * facing);
            }
        }
        Cube(cube.map(|[r, g, b, _]| [r, g, b]))
    }
}

/// Directions the open sky is sampled in for [`sky_shares`], spread evenly over the sphere: many
/// to each ray, so a bright patch of sky (the glow round the sun) is averaged over the share it
/// falls in rather than met or missed by one ray.
const SKY_SAMPLES: usize = 2048;

/// Precomputed directions of [`SKY_SAMPLES`] over the sphere, each paired with its nearest probe
/// ray index, and the sample count per ray (computed once).
pub(crate) fn sky_sample_assignments() -> (&'static [([f32; 3], usize)], &'static [u32; RAYS]) {
    static ASSIGNED: std::sync::OnceLock<(Vec<([f32; 3], usize)>, [u32; RAYS])> = std::sync::OnceLock::new();
    let (samples, counts) = ASSIGNED.get_or_init(|| {
        let rays = ray_directions();
        let mut counts = [0u32; RAYS];
        let mut samples = Vec::with_capacity(SKY_SAMPLES);
        for d in spiral::<SKY_SAMPLES>(false) {
            let nearest = (0..RAYS)
                .max_by(|&a, &b| integra_math::vec::dot(rays[a], d).total_cmp(&integra_math::vec::dot(rays[b], d)))
                .expect("rays");
            counts[nearest] += 1;
            samples.push((d, nearest));
        }
        (samples, counts)
    });
    (samples, counts)
}

/// The open sky's mean radiance over each of `rays`' shares of the sphere (the directions nearer
/// it than any other ray). What a probe loses where a surface hides a ray's share of the sky: a
/// single sample along the ray would make the share as bright as the sky is just there, and the
/// glow round the sun, many times the rest of the sky, would be lost whole with one ray and
/// darken every surface the probe lights far below what the sky gives.
fn sky_shares(lighting: &Lighting, _rays: &[[f32; 3]; RAYS]) -> [[f32; 3]; RAYS] {
    if let Some(shares) = crate::atmosphere::sky_shares(&lighting.sky, lighting.fog.haze) {
        return shares;
    }
    let (samples, counts) = sky_sample_assignments();
    let mut sum = [[0.0f32; 3]; RAYS];
    for &(d, nearest) in samples {
        let l = sky_radiance(lighting, d);
        (0..3).for_each(|k| sum[nearest][k] += l[k]);
    }
    std::array::from_fn(|i| sum[i].map(|c| c / counts[i].max(1) as f32))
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

/// The texture's bytes.
fn volume_bytes() -> usize {
    (COLUMNS * SLABS * VOLUME[1] * VOLUME[2]) as usize * 8
}

/// Where the volume's lowest cell `origin` is in the texture, across and along: a cell keeps its
/// place while the volume moves.
fn turned(origin: [i32; 3]) -> [u32; 2] {
    [0, 2].map(|k| origin[k].rem_euclid(VOLUME[k] as i32) as u32)
}

/// A box of the texture (its columns across within a slab, its rows and its layers).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    x: Range<u32>,
    y: Range<u32>,
    z: Range<u32>,
}

impl Part {
    /// The images it is written as: how many, each one's texels across, and how far apart they
    /// start. Of whole slabs all five are one, of parts of them each is its own.
    fn images(&self) -> (u32, usize, usize) {
        let [w, h, d] = [&self.x, &self.y, &self.z].map(|r| r.len());
        if self.x == (0..COLUMNS) { (1, w * SLABS as usize, w) } else { (SLABS, w, w * h * d) }
    }
}

/// The boxes of the texture that hold `cells`, some of the volume from `origin`: one, or more
/// where they go round.
fn parts(origin: [i32; 3], cells: &Cells) -> Vec<Part> {
    // Along an axis: the run from where the first is, and what of it goes round.
    let runs = |k: usize| {
        let (n, len) = (VOLUME[k], (cells.hi[k] - cells.lo[k]) as u32);
        let from = cells.lo[k].rem_euclid(n as i32) as u32;
        if len == n {
            vec![0..n]
        } else if from + len > n {
            vec![from..n, 0..from + len - n]
        } else {
            vec![from..from + len]
        }
    };
    let mut across = runs(0);
    // The first column is there again after the last.
    if across.iter().any(|x| x.start == 0) {
        match across.iter_mut().find(|x| x.end == VOLUME[0]) {
            Some(last) => last.end = COLUMNS,
            None => across.push(VOLUME[0]..COLUMNS),
        }
    }
    let y = (cells.lo[1] - origin[1]) as u32..(cells.hi[1] - origin[1]) as u32;
    runs(2).iter().flat_map(|z| across.iter().map(|x| Part { x: x.clone(), y: y.clone(), z: z.clone() })).collect()
}

/// What `sets` put in one box of the volume, whose lowest cell is `origin`: a cell's cube, its
/// sides' values in order, then its walls, four to a texel, in [`SLABS`] texels, each in its own
/// slab ([`Part::images`]).
fn texels(sets: &[Option<Stored>], origin: [i32; 3], part: &Part) -> Vec<[u16; 4]> {
    let (_, row, slab) = part.images();
    let h = part.y.len();
    let mut data = vec![[0u16; 4]; part.x.len() * h * part.z.len() * SLABS as usize];
    let volume = Cells::volume(origin);
    // Where a cell's first texel is, and where it is again in the column after the last.
    let places = |c: [i32; 3]| -> [Option<usize>; 2] {
        if !volume.holds(c) {
            return [None; 2];
        }
        let x = c[0].rem_euclid(VOLUME[0] as i32) as u32;
        let (y, z) = ((c[1] - origin[1]) as u32, c[2].rem_euclid(VOLUME[2] as i32) as u32);
        if !part.y.contains(&y) || !part.z.contains(&z) {
            return [None; 2];
        }
        let first = ((z - part.z.start) as usize * h + (y - part.y.start) as usize) * row;
        let at = |x: u32| part.x.contains(&x).then(|| first + (x - part.x.start) as usize);
        [at(x), if x == 0 { at(VOLUME[0]) } else { None }]
    };
    let mut put = |c: [i32; 3], cube: &Cube| {
        for at in places(c).into_iter().flatten() {
            for (t, values) in cube.0.as_flattened().chunks(4).enumerate() {
                for (to, &v) in data[at + t * slab].iter_mut().zip(values) {
                    *to = half(v);
                }
            }
        }
    };
    let held = || {
        let near = |s: &&Stored| s.lit > 0 && s.bounds.both(&volume).is_some();
        sets.iter().flatten().filter(near)
    };
    for s in held() {
        for (p, cube) in s.set.probes.iter().zip(&s.light) {
            put(p.cell, cube);
        }
        for &(cell, probe) in &s.set.fills {
            if let Some(cube) = s.light.get(probe as usize) {
                put(cell, cube);
            }
        }
    }
    // Of a cell between two sets each may know other walls.
    let mut words: Vec<(usize, u32)> = held()
        .flat_map(|s| &s.set.walls)
        .flat_map(|w| places(w.cell).into_iter().flatten().map(|at| (at, w.word())))
        .collect();
    words.sort_unstable();
    for one in words.chunk_by(|a, b| a.0 == b.0) {
        let word = one.iter().fold(0, |all, w| all | w.1);
        // As halves, which hold whole numbers up to 2048.
        let to = &mut data[one[0].0 + (SLABS as usize - 1) * slab][2..];
        (to[0], to[1]) = (half((word & 0x7ff) as f32), half((word >> 11) as f32));
    }
    data
}

/// Write a box of the volume, `data` (as [`texels`] gives it), to its texture.
fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &[[u16; 4]], part: &Part) {
    let (images, row, apart) = part.images();
    let (h, d) = (part.y.len(), part.z.len());
    for image in 0..images {
        uploads::write_texture(
            queue,
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: image * COLUMNS + part.x.start, y: part.y.start, z: part.z.start },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&data[image as usize * apart..][..row * h * d]),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32 * 8),
                rows_per_image: Some(h as u32),
            },
            wgpu::Extent3d { width: row as u32, height: h as u32, depth_or_array_layers: d as u32 },
        );
    }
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
            walls: Vec::new(),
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
            walls: Vec::new(),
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
                walls: Vec::new(),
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
            walls: Vec::new(),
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
            puddles: 0.0,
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
            walls: Vec::new(),
        };
        let cube = relight.probes(&set)[0];
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for (k, facing) in (0..3).flat_map(|k| [(k, 1.0), (k, -1.0)]) {
            let mut n = [0.0; 3];
            n[k] = facing;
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

    #[test]
    fn light_that_goes_on_is_told_from_light_that_jumps() {
        let a = Key::of(&lighting());
        let mut later = lighting();
        later.sun.direction[0] += 0.03;
        later.sun.color[2] *= 0.9;
        assert!(!a.close(&Key::of(&later)) && a.follows(&Key::of(&later)));
        later.sun.color[2] *= 0.5;
        assert!(!a.follows(&Key::of(&later)));
    }

    /// Probes in a box of cells, each hit by a few lamps' light, with fills and walls among them.
    fn scattered(lo: [i32; 3], size: [i32; 3], seed: u32) -> ProbeSet {
        let mut state = seed;
        let mut next = move || {
            state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            (state >> 12 ^ state) >> 8
        };
        let mut set = ProbeSet::default();
        let surfels = 64 + size.iter().product::<i32>() as u32 / 2;
        for _ in 0..surfels {
            let normal = integra_math::vec::normalize_or_zero([0, 1, 2].map(|_| (next() % 201) as f32 - 100.0));
            let shade = |n: u32| (n % 100) as f32 / 100.0;
            set.surfels.push(Surfel {
                albedo: [shade(next()), shade(next()), shade(next())],
                normal,
                open: shade(next()),
                sun: next(),
                lamp: [shade(next()); 3],
                always: [0.0; 3],
                probe: next() % (size.iter().product::<i32>() as u32),
                fill: 0.0,
            });
        }
        for i in 0..size.iter().product::<i32>() {
            let cell = [lo[0] + i % size[0], lo[1] + i / size[0] % size[1], lo[2] + i / size[0] / size[1]];
            if next() % 8 == 0 && !set.probes.is_empty() {
                set.fills.push((cell, next() % set.probes.len() as u32));
            } else {
                let rays = std::array::from_fn(|_| if next() % 3 == 0 { SKY } else { (next() % surfels) as u16 });
                set.probes.push(Probe { cell, rays });
            }
            if next() % 4 == 0 {
                set.walls.push(Walls { cell, at: [0, 1, 2].map(|_| (next() % 128) as u8) });
            }
        }
        set
    }

    /// The volume's texture, written as [`write`] writes the GPU's.
    struct Texture(Vec<[u16; 4]>);

    impl Texture {
        fn new() -> Texture {
            // What was never written reads as nothing the GPU's would hold.
            Texture(vec![[0xffff; 4]; volume_bytes() / 8])
        }

        fn write(&mut self, data: &[[u16; 4]], part: &Part) {
            let (images, row, apart) = part.images();
            let (h, across) = (part.y.len(), (COLUMNS * SLABS) as usize);
            for image in 0..images as usize {
                for (i, texel) in data[image * apart..][..row * h * part.z.len()].iter().enumerate() {
                    let x = image * COLUMNS as usize + part.x.start as usize + i % row;
                    let (y, z) = (part.y.start as usize + i / row % h, part.z.start as usize + i / row / h);
                    self.0[(z * VOLUME[1] as usize + y) * across + x] = *texel;
                }
            }
        }
    }

    fn indirect() -> Indirect {
        Indirect {
            sets: Vec::new(),
            lighting: None,
            round: 0,
            origin: None,
            stale: Vec::new(),
            gpu: None,
            relights: 0,
            uploads: 0,
        }
    }

    #[test]
    fn a_volume_written_as_it_changes_holds_what_one_written_whole_does() {
        let mut one = indirect();
        let ids: Vec<ProbesId> = (0..5)
            .map(|i| one.add(scattered([i * 17 - 40, -2 + i, (i * 31) % 60 - 30], [14, 6 + i, 12], 7 + i as u32)))
            .collect();
        let mut texture = Texture::new();
        let mut light = lighting();
        let mut eye = [3.0f32, 5.0, -8.0];
        let mut texels_written = 0;
        for step in 0..60 {
            // The camera walks round, climbs once, and is elsewhere at once; the light goes on.
            match step {
                20 => eye[1] += 40.0,
                40 => eye = [-900.0, 5.0, 700.0],
                41 => eye = [30.0, 5.0, 10.0],
                _ => {
                    eye[0] += 9.0 * (step as f32 * 0.3).cos();
                    eye[2] += 9.0 * (step as f32 * 0.3).sin();
                }
            }
            light.sun.direction[0] += if step % 5 == 0 { 0.02 } else { 0.0 };
            match step {
                10 => one.remove(ids[1]),
                30 => drop(one.add(scattered([-6, 0, -6], [12, 5, 12], 99))),
                50 => one.remove(ids[3]),
                _ => {}
            }
            one.relight(&light, &sky(&light));
            let origin = one.place(eye);
            one.move_to(origin);
            for part in one.take_stale(origin) {
                let data = texels(&one.sets, origin, &part);
                texels_written += data.len();
                texture.write(&data, &part);
            }
            let mut whole = Texture::new();
            let all = parts(origin, &Cells::volume(origin));
            for part in &all {
                whole.write(&texels(&one.sets, origin, part), part);
            }
            let wrong = (0..whole.0.len()).filter(|&i| whole.0[i] != texture.0[i]).count();
            assert_eq!(wrong, 0, "step {step}, the volume from {origin:?}");
        }
        assert!(texels_written * 8 < volume_bytes() * 15, "sixty frames wrote {texels_written} texels");
    }

    #[test]
    fn probes_lit_as_the_light_goes_on_end_as_if_lit_at_once() {
        let (mut one, mut other) = (indirect(), indirect());
        for i in 0..6 {
            for indirect in [&mut one, &mut other] {
                indirect.add(scattered([i * 12, 0, 0], [10, 6, 10], i as u32));
            }
        }
        let mut light = lighting();
        one.relight(&light, &sky(&light));
        assert!(one.sets.iter().flatten().all(|s| s.lit == 1), "all at once, the first time");
        light.sun.direction[0] += 0.02;
        let mut frames = 0;
        while one.sets.iter().flatten().any(|s| s.lit < 2) {
            one.relight(&light, &sky(&light));
            frames += 1;
        }
        assert!((3..=6).contains(&frames), "a few sets a frame: {frames} frames");
        other.relight(&light, &sky(&light));
        for (a, b) in one.sets.iter().flatten().zip(other.sets.iter().flatten()) {
            assert_eq!(a.light, b.light);
        }
        light.sun.color = [0.1; 3];
        one.relight(&light, &sky(&light));
        assert!(one.sets.iter().flatten().all(|s| s.lit == 3), "all at once, when the light jumps");
    }

    /// What the light of a town's probes costs the CPU (run by hand, in a release build:
    /// `cargo test -p integra-render --lib probes_cost -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn probes_cost() {
        let mut one = indirect();
        for i in 0..16 {
            one.add(scattered([(i % 4) * 24 - 48, 0, (i / 4) * 24 - 48], [24, 8, 24], i as u32));
        }
        let mut light = lighting();
        let time = |what: &str, run: &mut dyn FnMut()| {
            let mut best = f64::MAX;
            for _ in 0..12 {
                let start = std::time::Instant::now();
                run();
                best = best.min(start.elapsed().as_secs_f64() * 1e3);
            }
            eprintln!("{what}: {best:.3} ms");
        };
        let probes: usize = one.sets.iter().flatten().map(|s| s.set.probes.len()).sum();
        time(&format!("{probes} probes lit at once"), &mut || {
            light.sun.direction[0] += 1.0;
            one.relight(&light, &sky(&light));
        });
        time("the light going on, a frame", &mut || {
            light.sun.direction[0] += 0.02;
            one.relight(&light, &sky(&light));
        });
        let origin = [-48, 0, -48];
        time("the volume written whole", &mut || {
            for part in parts(origin, &Cells::volume(origin)) {
                std::hint::black_box(texels(&one.sets, origin, &part));
            }
        });
        let mut at = origin;
        time("the volume moved on eight cells", &mut || {
            one.origin = Some(at);
            one.stale.clear();
            at[0] = if at[0] == origin[0] { origin[0] + 8 } else { origin[0] };
            one.move_to(at);
            for part in one.take_stale(at) {
                std::hint::black_box(texels(&one.sets, at, &part));
            }
        });
        time("a set of it written", &mut || {
            for part in parts(at, &one.sets[5].as_ref().unwrap().bounds.both(&Cells::volume(at)).unwrap()) {
                std::hint::black_box(texels(&one.sets, at, &part));
            }
        });
    }
}
