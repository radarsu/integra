//! Effects: what the elements look like (fire, smoke, steam, sparks, puddles, ice, oil, charred
//! ground, drifts of snow, lightning) and the light they give, drawn over the scene.
//!
//! - **Particles** ([`EffectParticle`]): camera-facing sprites, or sprites stretched between two points
//!   (a flame from its root to its tip, a spark along its trail, a bolt of lightning between two
//!   points), or lying flat on the ground (a ripple, the glow of a fire on the ground). Each is
//!   shaded procedurally by its [`EffectSprite`] kind: turbulent flames hot at the core, rolling smoke
//!   lit by the sun, the sky and the fires in it, embers, glows, jagged arcs, drops, bubbles, ice
//!   shards. They are blended over the scene back to front (premultiplied alpha: a glow is light
//!   added, smoke hides what is behind it), fade where they meet what stands behind them (where
//!   the prepass depth is there), and are fogged like everything else. Ordering uses depth along
//!   the camera's forward direction, so off-axis puffs cannot hide nearer ones by radial distance.
//!   Equal depths keep insertion order. Both particle paths share a stable float radix sort with
//!   retained scratch storage (small lists use the standard stable sort).
//! - **Patches** ([`Patch`]): one cell of a surface lying on the ground (a puddle, an oil slick,
//!   ice, venom, a bed of embers, scorched earth), draped over the ground by its corners' heights.
//!   Each knows how much of the same surface its eight neighbours hold, so a surface's outline is
//!   an organic blob with noisy edges rather than a staircase of squares, and a cell that is
//!   drying up or burning out shrinks from its edges. Shaded with the scene's lighting and sky
//!   reflections.
//! - **Lights** ([`PointLight`], [`Lamp`]): local lights that light every surface, the grass,
//!   the smoke and the mist (lights.rs): fires flickering on the ground, trees and faces round
//!   them, lightning flashing blue, a town's lanterns, lit windows and hearths.
//! - **Veil** ([`Veil`]): a cloud the camera stands in (smoke); everything seen fades into it with
//!   distance, sky included, so nothing can be seen out of a smoke cloud from inside it.
//! - **Burns** ([`Burns`]): where the grass is burnt or burning, so a fire that ran over a meadow
//!   leaves blackened stubble behind, its blades glowing while they burn.
//!
//! Effects are presentation: the caller makes them every frame from whatever it shows (a
//! simulation's field, a status on a body) and the clock, and the renderer keeps nothing.

use bytemuck::{Pod, Zeroable};

use crate::InstanceBuffer;
use crate::fill::{Fill, FillStats, Screen, Soft};
use crate::lights::{Lamp, PointLight};

/// How a [`EffectParticle`] is drawn.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectSprite {
    /// A tongue of fire from `position` (its root) along `axis` (to its tip), `size` its half
    /// width: turbulent, white-hot at the core, through yellow and orange to dark red tips that
    /// break up into wisps as it rises (`age` 0..1: young and full to old and thin).
    Flame = 0,
    /// A puff of smoke, steam or vapour centred at `position`, `size` its radius: billowing,
    /// lit by the sun, the sky and the lights near it, `emissive` the glow of fire below it.
    Smoke = 1,
    /// A spark or ember: a hot streak from `position` back along `axis` (its trail).
    Ember = 2,
    /// A soft glow of light centred at `position` (`size` its radius).
    Glow = 3,
    /// A bolt of lightning from `position` to `position + axis`, `size` the half width of its
    /// glow: a jagged white core in a coloured glow, jumping to a new path many times a second.
    Arc = 4,
    /// A drop of liquid falling along `axis` (its trail): a glint and a streak.
    Drop = 5,
    /// A bubble (`size` its radius) that swells and bursts as `age` runs to 1.
    Bubble = 6,
    /// A splinter of ice: a sharp, faceted, glinting crystal.
    Shard = 7,
    /// A ring spreading over a surface (a ripple, a shock), radius `size` · `age`, flat.
    Ring = 8,
    /// A lightning bolt from `position` (where it leaves the cloud) to `position + axis` (where it
    /// strikes), tens of metres long: a jagged, branching white-hot core in a blue-violet glow,
    /// `size` the core's half width; `seed` picks its path and branches, `age` 0..1 its life:
    /// the full flash at 0, flickering re-strokes, then fading out.
    Bolt = 9,
    /// A billow of fire centred at `position`, its body about seven tenths of `size` across (the
    /// rest is room for its billows and tongues): a roiling mass of flame that hides what is
    /// behind it where it is thick, lumps of yellow heat between redder creases, white at its
    /// heart, deep red at its skin and ragged with soot at its rim, so it keeps its shape against
    /// a bright sky as against a dark one. `axis`, when given, is its stream (the way and how far
    /// its flames are drawn back, metres): seen from the side it is a comet, round ahead with
    /// tongues tearing off behind; seen along it, the round billow. `spin` then turns its head's
    /// billows over (radians; with no stream it turns the whole sprite). `age` 0..1 cools it:
    /// its heart dims, soot crusts its lumps and the glow is left in the creases, until it is
    /// black smoke breaking up. `emissive` its light's multiple.
    Blaze = 10,
}

impl EffectSprite {
    /// Draw it lying on the ground (in the XZ plane, turned by `spin`) instead of facing the
    /// camera: a fire's glow on the ground. Rings always lie flat.
    pub const FLAT: u32 = 0x100;
}

/// One particle.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct EffectParticle {
    /// A sprite's centre; where a stretched one starts (a flame's root, a spark's head).
    pub position: [f32; 3],
    /// Half its width, metres (a sprite's radius).
    pub size: f32,
    /// Linear RGB: what it reflects (smoke, drops) or the colour of its light (fire, glows).
    pub color: [f32; 3],
    /// How much of it there is, 0..1.
    pub alpha: f32,
    /// Stretched kinds: from `position` to the other end, metres.
    pub axis: [f32; 3],
    /// Turn in its own plane, radians.
    pub spin: f32,
    /// A [`EffectSprite`] as `u32`, with [`EffectSprite::FLAT`] to lie flat.
    pub kind: u32,
    /// Light it gives, as a multiple of `color` (fire, sparks; above about 1 it blooms). For
    /// smoke: how much the fire under it lights it from below.
    pub emissive: f32,
    /// 0..1: which of its kind it is (its own turbulence, its own bolt).
    pub seed: f32,
    /// 0..1: how far through its life it is.
    pub age: f32,
}

impl EffectParticle {
    pub fn new(kind: EffectSprite, position: [f32; 3], size: f32, color: [f32; 3]) -> EffectParticle {
        EffectParticle {
            position,
            size,
            color,
            alpha: 1.0,
            axis: [0.0; 3],
            spin: 0.0,
            kind: kind as u32,
            emissive: 0.0,
            seed: 0.0,
            age: 0.0,
        }
    }

    pub fn with_axis(mut self, axis: [f32; 3]) -> EffectParticle {
        self.axis = axis;
        self
    }

    pub fn with_alpha(mut self, alpha: f32) -> EffectParticle {
        self.alpha = alpha;
        self
    }

    pub fn with_emissive(mut self, emissive: f32) -> EffectParticle {
        self.emissive = emissive;
        self
    }

    pub fn with_seed(mut self, seed: f32) -> EffectParticle {
        self.seed = seed;
        self
    }

    pub fn with_age(mut self, age: f32) -> EffectParticle {
        self.age = age;
        self
    }

    pub fn with_spin(mut self, spin: f32) -> EffectParticle {
        self.spin = spin;
        self
    }

    /// Lying on the ground instead of facing the camera.
    pub fn flat(mut self) -> EffectParticle {
        self.kind |= EffectSprite::FLAT;
        self
    }

    /// One of a family alike (a fire's tongues, a cloud's billows) drawn at `keep` share of them
    /// (0..1), chosen by its seed as the fill budget chooses (`fill::weight`): not drawn (`None`),
    /// or standing in for those that are not, thicker by as much (as `Particle::kept`). One with
    /// no seed, and a bolt, are always drawn as they are.
    pub fn kept(self, keep: f32) -> Option<EffectParticle> {
        let seed = Soft::seed(&self);
        if seed == 0.0 || keep >= 1.0 {
            return Some(self);
        }
        let keep = keep.max(1e-3);
        let weight = crate::fill::weight(seed, keep);
        (weight > 0.0).then(|| {
            let mut p = self;
            p.stand_in(keep, weight);
            p
        })
    }

    /// `particles` from `from` on, each drawn as [`EffectParticle::kept`] draws it at `keep`
    /// share of those alike, in their order (as `Particle::keep`).
    pub fn keep(particles: &mut Vec<EffectParticle>, from: usize, keep: f32) {
        if keep >= 1.0 {
            return;
        }
        let mut kept = from;
        for i in from..particles.len() {
            if let Some(p) = particles[i].kept(keep) {
                particles[kept] = p;
                kept += 1;
            }
        }
        particles.truncate(kept);
    }

    /// Whether its quad runs along its `axis` (a flame, a streak, a bolt, a blaze's stream).
    fn stretched(&self) -> bool {
        matches!(self.kind & 0xff, 0 | 2 | 4 | 5 | 9 | 10)
    }

    /// The point sorting goes by: the middle of a stretched one.
    fn middle(&self) -> [f32; 3] {
        let k = if self.stretched() { 0.5 } else { 0.0 };
        [0, 1, 2].map(|i| self.position[i] + self.axis[i] * k)
    }

    /// Enclose the entire quad, including round caps and the flat sprite's depth pull.
    fn reach(&self) -> f32 {
        let axis = if self.stretched() { self.axis.iter().map(|v| v * v).sum::<f32>().sqrt() * 0.5 } else { 0.0 };
        // Bolts include the branches and glow: BOLT_REACH in effects.wgsl.
        let width = if self.kind & 0xff == EffectSprite::Bolt as u32 { 36.0 } else { std::f32::consts::SQRT_2 };
        axis + self.size * width + 0.04
    }
}

/// An effect particle as the fill budget sees it (`fill.rs`).
impl Soft for EffectParticle {
    fn centre(&self) -> [f32; 3] {
        self.middle()
    }

    fn reach(&self) -> f32 {
        // Its quad's half extent (not `reach`'s, which encloses its corners for culling).
        let kind = self.kind & 0xff;
        let axis = if self.stretched() { self.axis.iter().map(|v| v * v).sum::<f32>().sqrt() * 0.5 } else { 0.0 };
        let wide = if kind == EffectSprite::Bolt as u32 { 36.0 } else { 1.0 };
        axis + self.size.max(0.0) * wide
    }

    fn turned(&self) -> bool {
        self.kind & EffectSprite::FLAT != 0 || matches!(self.kind & 0xff, 0 | 2 | 4 | 5 | 8 | 9)
    }

    fn cost(&self) -> f32 {
        match self.kind & 0xff {
            1 | 10 => 1.0,
            9 => 0.8,
            0 => 0.7,
            4 => 0.6,
            7 => 0.4,
            5 | 6 => 0.3,
            _ => 0.2,
        }
    }

    fn hides(&self) -> f32 {
        // A billow's heart is dense (effects.wgsl `shade_smoke`); a round billow of fire's too,
        // until it breaks up (`shade_blaze`: one drawn out has its heart at one end).
        match self.kind & 0xff {
            1 => 0.6 * self.alpha.clamp(0.0, 1.0),
            10 if self.axis == [0.0; 3] && self.age < 0.6 => 0.8 * self.alpha.clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    fn gone(&self, _depth: f32) -> bool {
        // Discarded wherever it is this faint (effects.wgsl).
        self.alpha <= 0.002
    }

    fn seed(&self) -> f32 {
        // A bolt is one of its own: never thinned.
        if self.kind & 0xff == EffectSprite::Bolt as u32 { 0.0 } else { self.seed }
    }

    fn stand_in(&mut self, kept: f32, weight: f32) {
        let thick = 1.0 - (1.0 - self.alpha.clamp(0.0, 1.0)).powf(1.0 / kept);
        self.alpha = thick * weight;
    }
}

/// What a [`Patch`] of surface is.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// A puddle: a thin film of water mirroring the sky, rippling, with a dark wet rim.
    Water = 0,
    /// An oil slick: black, glassy, with a rainbow sheen.
    Oil = 1,
    /// A slab of ice: frosted, cracked, glinting, with a bright rim.
    Ice = 2,
    /// A pool of venom: dark green, glowing, scummed, bubbling.
    Venom = 3,
    /// Burning ground: charred, with cracks of glowing embers pulsing through it (`emissive`).
    Embers = 4,
    /// Scorched earth: black char and grey ash, the last embers dying in it (`emissive`).
    Scorch = 5,
    /// A drift of snow: bright, soft, finely sparkling, mounded at its heart, its edges feathered
    /// into what lies around it; ice-blue in shadow.
    Snow = 6,
}

impl Cover {
    /// Current runs through it: arcs crawl over it and it glows (`emissive`), flickering.
    pub const ELECTRIC: u32 = 0x100;
    /// Draw only what goes over the surface (the current), not the surface itself: over water
    /// drawn already (a lake).
    pub const OVERLAY: u32 = 0x200;
}

/// One cell of a surface on the ground.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Patch {
    /// The cell's centre, on the surface it lies on.
    pub center: [f32; 3],
    /// The side of a cell, metres.
    pub cell: f32,
    /// The ground's height relative to `center.y` one cell from the centre in each diagonal
    /// direction: (-x, -z), (+x, -z), (-x, +z), (+x, +z). The patch spreads up to half a cell
    /// beyond its own cell (organic edges) and is draped over these.
    pub corners: [f32; 4],
    /// Linear RGB: the surface's own colour (its body, under the reflections).
    pub color: [f32; 3],
    /// How much of the cell it covers, 0..1: drying, melting or burning out, it shrinks from
    /// its edges.
    pub amount: f32,
    /// A [`Cover`] as `u32`, maybe with [`Cover::ELECTRIC`].
    pub kind: u32,
    /// How much of the same surface each neighbouring cell holds (0..255, as `amount`), one byte
    /// each, in the order (-1,-1) (0,-1) (1,-1) (-1,0) (1,0) (-1,1) (0,1) (1,1) of (x, z) cell
    /// offsets, little-endian in the two words. [`Patch::neighbourhood`] packs them.
    pub neighbours: [u32; 2],
    /// Light it gives (embers, current), as a multiple of its glow colour.
    pub emissive: f32,
}

impl Patch {
    /// The offsets of [`Patch::neighbours`], in order.
    pub const NEIGHBOURS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];

    /// Pack the neighbours' amounts (0..1, in [`Patch::NEIGHBOURS`] order).
    pub fn neighbourhood(amounts: [f32; 8]) -> [u32; 2] {
        let byte = |a: f32| (a.clamp(0.0, 1.0) * 255.0).round() as u32;
        let word = |s: &[f32]| s.iter().enumerate().fold(0u32, |w, (i, &a)| w | byte(a) << (8 * i));
        [word(&amounts[..4]), word(&amounts[4..])]
    }
}

/// Surfaces laid over a square grid, cell by cell, and how their cells neighbour each other:
/// worked out once for the cells as they lie ([`Surfaces::lay`]), so the patches of a surface
/// whose cells stay where they are (only drying, melting or burning out) find their neighbours'
/// amounts by index, frame after frame, with no lookup by coordinates
/// ([`Surfaces::neighbourhood`]).
///
/// A cell's cover is any number the caller tells surfaces apart by (a [`Cover`], or finer). Its
/// neighbours are the eight round it ([`Patch::NEIGHBOURS`]) holding the same cover at about its
/// height (a puddle on a platform does not run into the one on the floor beside it). It lies on
/// its surface's edge where a side of it is open or another cover's ([`Surfaces::edge`]): what a
/// ragged outline is drawn from.
#[derive(Clone, Debug, Default)]
pub struct Surfaces {
    grid: integra_math::grid::Grid,
    /// Per cell, in the order laid: where, its cover and height, its neighbours' cells
    /// ([`Grid::NONE`](integra_math::grid::Grid::NONE) for none) and whether it is on an edge.
    cells: Vec<(integra_math::grid::Coord, u32, f32)>,
    neighbours: Vec<[u32; 8]>,
    edge: Vec<bool>,
}

impl Surfaces {
    /// Lay `cells` (where each lies, its cover and the height it lies at), in the order their
    /// patches are drawn: neighbours hold the same cover less than `tolerance` metres above or
    /// below. What was laid before is forgotten (its storage kept).
    pub fn lay(&mut self, cells: impl IntoIterator<Item = (integra_math::grid::Coord, u32, f32)>, tolerance: f32) {
        use integra_math::grid::{FOUR, Grid};
        self.grid.clear();
        self.cells.clear();
        self.cells.extend(cells);
        for (k, &(at, _, _)) in self.cells.iter().enumerate() {
            self.grid.insert(at, k as u32);
        }
        let (grid, cells) = (&self.grid, &self.cells);
        self.neighbours.clear();
        self.neighbours.extend(cells.iter().map(|&(at, cover, level)| {
            grid.around(at, &Patch::NEIGHBOURS).map(|n| {
                let alike = n != Grid::NONE && {
                    let (_, c, l) = cells[n as usize];
                    c == cover && (l - level).abs() < tolerance
                };
                if alike { n } else { Grid::NONE }
            })
        }));
        self.edge.clear();
        self.edge.extend(cells.iter().map(|&(at, cover, _)| {
            grid.around(at, &FOUR).iter().any(|&n| n == Grid::NONE || cells[n as usize].1 != cover)
        }));
    }

    /// The cells laid.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The cell laid at `at`, if one is: its index in the order laid.
    pub fn find(&self, at: integra_math::grid::Coord) -> Option<usize> {
        self.grid.get(at).map(|k| k as usize)
    }

    /// Whether cell `i` (in the order laid) lies on its surface's edge.
    pub fn edge(&self, i: usize) -> bool {
        self.edge[i]
    }

    /// Cell `i`'s [`Patch::neighbours`], each cell holding `amounts` of its cover (in the order
    /// laid).
    pub fn neighbourhood(&self, i: usize, amounts: &[f32]) -> [u32; 2] {
        Patch::neighbourhood(
            self.neighbours[i].map(|n| if n == integra_math::grid::Grid::NONE { 0.0 } else { amounts[n as usize] }),
        )
    }
}

/// A cloud the camera is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Veil {
    /// Linear RGB: what it reflects.
    pub color: [f32; 3],
    /// How much of the light it lets through per metre is lost (2: nothing a metre away shows
    /// clearly; 0: no veil).
    pub density: f32,
}

/// Texels per side the renderer's [`Burns`] map holds at most.
pub const BURNS_SIZE: u32 = 256;

/// Where the ground cover (grass) is burnt or burning, on a square grid over the ground: burnt
/// blades shrink to blackened stubble, burning ones glow at their tips.
#[derive(Clone, Copy, Debug)]
pub struct Burns<'a> {
    /// World (x, z) of the grid's corner (texel (0, 0)'s lowest x and z).
    pub origin: [f32; 2],
    /// Metres per texel.
    pub cell: f32,
    /// Texels per side, at most [`BURNS_SIZE`].
    pub size: u32,
    /// Two bytes per texel, rows along +z, columns along +x: how burnt (0 untouched .. 255 burnt
    /// away) and how hot (0 .. 255 ablaze).
    pub texels: &'a [u8],
}

/// Everything effects draw this frame.
#[derive(Clone, Copy, Debug)]
pub struct Effects<'a> {
    pub particles: &'a [EffectParticle],
    pub patches: &'a [Patch],
    /// Any number, taken as they are (a spark, a flash): see lights.rs for how many are used.
    pub lights: &'a [PointLight],
    /// Any number of lights that stay (lanterns, windows, braziers, hearths), each flickered,
    /// faded with distance and maybe shadowed by the renderer (lights.rs).
    pub lamps: &'a [Lamp],
    pub veil: Option<Veil>,
    pub burns: Option<Burns<'a>>,
}

impl Effects<'_> {
    pub const NONE: Effects<'static> =
        Effects { particles: &[], patches: &[], lights: &[], lamps: &[], veil: None, burns: None };
}

/// The effects' instance buffers.
pub(crate) struct EffectBuffers {
    particles: InstanceBuffer<EffectParticle>,
    patches: InstanceBuffer<Patch>,
    sorted: Vec<EffectParticle>,
    /// Each drawn particle's depth along the view, in drawn order (`soft_order.rs`).
    depths: Vec<f32>,
    keys: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    fill: Fill,
}

impl EffectBuffers {
    pub(crate) fn new(device: &wgpu::Device) -> EffectBuffers {
        EffectBuffers {
            particles: InstanceBuffer::new(device, "particles"),
            patches: InstanceBuffer::new(device, "patches"),
            sorted: Vec::new(),
            depths: Vec::new(),
            keys: Vec::new(),
            scratch: Vec::new(),
            fill: Fill::default(),
        }
    }

    /// Cull before sorting; reuse both the sorting keys and the packed instances. The particles
    /// are fitted to `fill` screens of weighted fill as `screen` sees them (`fill.rs`): returns
    /// what the budget did.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        effects: &Effects,
        screen: &Screen,
        visible: impl Fn([f32; 3], f32) -> bool,
        fill: f32,
    ) -> FillStats {
        let (eye, forward) = (screen.eye, screen.forward);
        sort_particles(effects.particles, eye, forward, visible, &mut self.keys, &mut self.scratch, &mut self.sorted);
        let stats = self.fill.fit(&mut self.sorted, screen, fill);
        self.particles.upload(device, queue, &self.sorted);
        self.patches.upload(device, queue, effects.patches);
        self.depths.clear();
        self.depths.extend(self.sorted.iter().map(|p| integra_math::vec::dot(integra_math::vec::sub(p.middle(), eye), forward)));
        stats
    }

    /// Each drawn particle's depth along the view, in drawn order.
    pub(crate) fn depths(&self) -> &[f32] {
        &self.depths
    }

    /// Patches and effect particles drawn (two triangles each).
    pub(crate) fn counts(&self) -> (u32, u32) {
        (self.patches.len, self.particles.len)
    }

    pub(crate) fn draw_patches(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        if self.patches.len == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, self.patches.buffer.slice(..));
        pass.draw(0..6, 0..self.patches.len);
    }

    /// `count` particles from `start` in drawn order (a run of `soft_order.rs`).
    pub(crate) fn draw_particles(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        start: u32,
        count: u32,
    ) {
        if count == 0 {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, self.particles.buffer.slice(..));
        pass.draw(0..6, start..start + count);
    }
}

pub(crate) fn sort_particles(
    particles: &[EffectParticle],
    eye: [f32; 3],
    forward: [f32; 3],
    visible: impl Fn([f32; 3], f32) -> bool,
    keys: &mut Vec<(f32, u32)>,
    scratch: &mut Vec<(f32, u32)>,
    sorted: &mut Vec<EffectParticle>,
) {
    keys.clear();
    sorted.clear();
    keys.extend(
        particles
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.alpha > 0.0
                    && p.size > 0.0
                    && [p.size, p.alpha, p.spin, p.emissive, p.seed, p.age]
                        .iter()
                        .chain(p.position.iter())
                        .chain(p.axis.iter())
                        .chain(p.color.iter())
                        .all(|v| v.is_finite())
            })
            .filter_map(|(i, p)| {
                let m = p.middle();
                let d = [m[0] - eye[0], m[1] - eye[1], m[2] - eye[2]];
                // Screen-aligned smoke quads have constant view depth, even off-axis. Radial
                // distance can put a nearer puff behind a farther one where they overlap.
                let depth = integra_math::vec::dot(d, forward);
                let mut reach = p.reach();
                if p.kind & EffectSprite::FLAT != 0 || p.kind & 0xff == EffectSprite::Ring as u32 {
                    reach += 0.01 + (integra_math::vec::dot(d, d).sqrt() + reach) * 0.0015;
                }
                visible(m, reach).then_some((depth, i as u32))
            }),
    );
    crate::sort::stable_descending(keys, scratch);
    sorted.extend(keys.iter().map(|&(_, i)| particles[i as usize]));
}

/// The particle instance layout the shader reads.
pub(crate) const PARTICLE_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Uint32, 4 => Float32x3
];

/// The patch instance layout the shader reads.
pub(crate) const PATCH_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Uint32, 4 => Uint32x2, 5 => Float32
];

impl EffectBuffers {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.particles.buffer);
        walk.buffer(crate::GpuUse::Frame, &self.patches.buffer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_know_their_neighbours_of_their_cover_and_their_edges() {
        // A 3×3 puddle (cover 1) at the floor, one cell of ice (cover 2) east of its middle row,
        // and one of the puddle's cells up on a step.
        let mut cells: Vec<((i32, i32), u32, f32)> =
            (0..3).flat_map(|j| (0..3).map(move |i| ((i, j), 1, 0.0))).collect();
        cells.push(((3, 1), 2, 0.0));
        cells[0].2 = 1.0;
        let mut surfaces = Surfaces::default();
        surfaces.lay(cells.iter().copied(), 0.3);
        assert_eq!(surfaces.len(), 10);
        let middle = surfaces.find((1, 1)).unwrap();
        assert!(!surfaces.edge(middle), "the middle is the puddle's on every side");
        assert!(surfaces.edge(surfaces.find((2, 1)).unwrap()), "beside the ice");
        assert!(surfaces.edge(surfaces.find((3, 1)).unwrap()) && surfaces.find((5, 5)).is_none());
        let amounts: Vec<f32> = (0..10).map(|k| k as f32 / 10.0).collect();
        // The middle's neighbours in `Patch::NEIGHBOURS` order, all of its own cover but the one
        // up on the step.
        let mut want = [0.0; 8];
        for (k, (di, dj)) in Patch::NEIGHBOURS.iter().enumerate() {
            let n = surfaces.find((1 + di, 1 + dj)).unwrap();
            want[k] = if (1 + di, 1 + dj) == (0, 0) { 0.0 } else { amounts[n] };
        }
        assert_eq!(surfaces.neighbourhood(middle, &amounts), Patch::neighbourhood(want));
        let ice = surfaces.find((3, 1)).unwrap();
        assert_eq!(surfaces.neighbourhood(ice, &amounts), [0, 0], "no neighbour of its own cover");
    }

    #[test]
    fn effect_particles_kept_at_a_share_stand_in_for_those_dropped() {
        let flames: Vec<EffectParticle> = (1..=400)
            .map(|k| {
                EffectParticle::new(EffectSprite::Flame, [0.0; 3], 0.3, [1.0; 3])
                    .with_alpha(0.4)
                    .with_seed(k as f32 / 401.0)
            })
            .collect();
        let mut kept = vec![EffectParticle::new(EffectSprite::Glow, [0.0; 3], 1.0, [1.0; 3]).with_alpha(0.5)];
        kept.extend(flames.iter().copied());
        EffectParticle::keep(&mut kept, 1, 0.5);
        assert_eq!(kept[0].alpha, 0.5, "before `from`, untouched");
        let n = kept.len() - 1;
        assert!((150..=250).contains(&n), "about half kept: {n}");
        assert!(kept[1..].iter().filter(|p| p.alpha > 0.4 + 1e-4).count() > n / 2, "thicker, standing in");
        let mut again = flames.clone();
        EffectParticle::keep(&mut again, 0, 0.5);
        assert_eq!(&kept[1..], &again[..], "the same ones each time");
        let bolt = EffectParticle::new(EffectSprite::Bolt, [0.0; 3], 0.1, [1.0; 3]).with_seed(0.5);
        assert_eq!(bolt.kept(0.01), Some(bolt), "a bolt is one of its own");
        assert_eq!(flames[3].kept(1.0), Some(flames[3]));
    }

    #[test]
    fn billboard_blending_matches_view_depth_reference() {
        use crate::*;

        const SIZE: u32 = 192;
        let renderer = match pollster::block_on(Renderer::headless(SIZE, SIZE, crate::Settings::default())) {
            Ok(renderer) => renderer,
            Err(error) => {
                eprintln!("skipped: {error}");
                return;
            }
        };
        let renderer = Box::leak(Box::new(renderer));
        let mut settings = renderer.settings();
        settings.image_samples = 1;
        settings.shadow_resolution = 64;
        pollster::block_on(renderer.set_settings(settings));
        // Red is closer along the view direction, but farther from the eye radially.
        // These screen-aligned quads overlap without intersecting one another.
        let particles = [
            EffectParticle::new(EffectSprite::Smoke, [1.0, 0.0, -5.0], 1.6, [1.0, 0.0, 0.0]).with_emissive(1.0),
            EffectParticle::new(EffectSprite::Smoke, [0.0, 0.0, -5.05], 1.6, [0.0, 0.0, 1.0]).with_emissive(1.0),
        ];
        let frame = Frame {
            vfx: crate::Vfx::NONE,
            camera: Camera {
                eye: [0.0; 3],
                target: [0.0, 0.0, -1.0],
                fov_y: 0.8,
                near: 0.1,
                far: 50.0,
                up: Camera::UP,
            },
            models: &[],
            boxes: &[],
            box_sets: &[],
            spheres: &[],
            meshes: &[],
            particles: &[],
            blades: Blades::NONE,
            effects: Effects { particles: &particles, ..Effects::NONE },
            guides: Guides::NONE,
            lighting: Lighting::studio(),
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
            lens: crate::Lens::PLAY,
            clearing: crate::Clearing::NONE,
            tags: crate::Tags::NONE,
            handover: crate::Handover::NONE,
        };
        let draw = |renderer: &mut Renderer, reference| {
            renderer.ensure_composite(IMAGE_FORMAT);
            let plan = renderer.prepare(&frame, [0.0; 2], false, 1.0, true, false);
            if reference {
                // Independent oracle: explicitly submit blue, then red. Their planes have
                // constant depths 5.05 and 5.0 respectively, just as in the reference engines.
                renderer.effects.particles.upload(&renderer.device, &renderer.queue, &[particles[1], particles[0]]);
            }
            let Output::Image { texture } = &renderer.output else { unreachable!() };
            let view = texture.create_view(&Default::default());
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            renderer.encode(&mut encoder, &plan, &view, IMAGE_FORMAT, true);
            renderer.queue.submit([encoder.finish()]);
            renderer.read_image().unwrap()
        };
        let actual = draw(renderer, false);
        let reference = draw(renderer, true);
        if let Ok(directory) = std::env::var("INTEGRA_SORT_IMAGES") {
            for (name, image) in [("actual", &actual), ("reference", &reference)] {
                let file = std::fs::File::create(format!("{directory}/{name}.png")).unwrap();
                let mut png = png::Encoder::new(file, SIZE, SIZE);
                png.set_color(png::ColorType::Rgba);
                png.set_depth(png::BitDepth::Eight);
                png.write_header().unwrap().write_image_data(image).unwrap();
            }
        }
        let changed =
            actual.as_chunks::<4>().0.iter().zip(reference.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 0, "overlapping billboards must match explicit far-to-near submission");
    }

    /// Billows of fire before a sunlit pale wall and before a dark one: young to burnt out, round
    /// (above) and drawn out into comets (below). `INTEGRA_BLAZE_IMAGES=DIR` keeps the pictures.
    #[test]
    fn a_blaze_is_hot_at_its_heart_hides_what_is_behind_it_and_burns_out_to_soot() {
        use crate::*;

        const SIZE: (u32, u32) = (1200, 520);
        const AGES: [f32; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 0.95];
        let renderer = match pollster::block_on(Renderer::headless(SIZE.0, SIZE.1, crate::Settings::default())) {
            Ok(renderer) => renderer,
            Err(error) => {
                eprintln!("skipped: {error}");
                return;
            }
        };
        let renderer = Box::leak(Box::new(renderer));
        let x = |i: usize| (i as f32 - 2.5) * 1.95 - 0.35;
        let mut particles = Vec::new();
        for (i, age) in AGES.into_iter().enumerate() {
            let seed = 0.13 + 0.14 * i as f32;
            let round = EffectParticle::new(EffectSprite::Blaze, [x(i), 1.45, -6.0], 1.1, [1.0, 0.36, 0.07])
                .with_emissive(2.4)
                .with_seed(seed)
                .with_age(age);
            particles.push(round);
            particles.push(
                EffectParticle { position: [x(i), -1.3, -6.0], size: 0.8, ..round }
                    .with_axis([1.3, 0.12, 0.0])
                    .with_spin(0.7),
            );
        }
        let mut draw = |wall: [f32; 3], time: f32, name: &str| {
            let boxes = [Instance::new([0.0, 0.0, -12.0], [40.0, 40.0, 0.5], wall)];
            let frame = Frame {
                vfx: crate::Vfx::NONE,
                camera: Camera {
                    eye: [0.0; 3],
                    target: [0.0, 0.0, -1.0],
                    fov_y: 0.8,
                    near: 0.1,
                    far: 80.0,
                    up: Camera::UP,
                },
                models: &[],
                boxes: &boxes,
                box_sets: &[],
                spheres: &[],
                meshes: &[],
                particles: &[],
                blades: Blades::NONE,
                effects: Effects { particles: &particles, ..Effects::NONE },
                guides: Guides::NONE,
                lighting: Lighting::default(),
                outlines: false,
                ui: None,
                time,
                wind: [0.0; 2],
                speed: Speed::NONE,
                engulf: Engulf::NONE,
                slow: Slow::NONE,
                impacts: [ImpactPulse::NONE; 2],
                edge: EdgePulse::NONE,
                weather: Weather::NONE,
                lens: crate::Lens::PLAY,
                clearing: crate::Clearing::NONE,
                tags: crate::Tags::NONE,
                handover: crate::Handover::NONE,
            };
            let image = renderer.render_image(&frame).unwrap();
            if let Ok(directory) = std::env::var("INTEGRA_BLAZE_IMAGES") {
                let file = std::fs::File::create(format!("{directory}/{name}.png")).unwrap();
                let mut png = png::Encoder::new(file, SIZE.0, SIZE.1);
                png.set_color(png::ColorType::Rgba);
                png.set_depth(png::BitDepth::Eight);
                png.write_header().unwrap().write_image_data(&image).unwrap();
            }
            image
        };
        let bright = draw([0.78, 0.66, 0.5], 1.0, "bright");
        draw([0.78, 0.66, 0.5], 1.12, "bright-later");
        draw([0.02, 0.022, 0.03], 1.0, "dark");
        // Where a point `at` of the world (in the plane the billows stand in) is on the picture.
        let pixel = |at: [f32; 2]| {
            let half = (0.8f32 * 0.5).tan() * 6.0;
            let px = (at[0] / (half * SIZE.0 as f32 / SIZE.1 as f32) * 0.5 + 0.5) * SIZE.0 as f32;
            let py = (0.5 - at[1] / half * 0.5) * SIZE.1 as f32;
            let i = (py as usize * SIZE.0 as usize + px as usize) * 4;
            [bright[i] as f32, bright[i + 1] as f32, bright[i + 2] as f32]
        };
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let wall = pixel([x(0) + 0.9, 0.1]);
        let heart = pixel([x(0), 1.45]);
        assert!(heart[0] > 230.0 && heart[0] > heart[2] + 20.0, "a young billow's heart burns: {heart:?}");
        // Burnt out: black smoke over the wall, wherever its lumps lie about its middle.
        let old: Vec<f32> = [[0.0, 0.0], [0.15, 0.1], [-0.15, 0.1], [0.1, -0.15], [-0.1, -0.15]]
            .map(|d| luma(pixel([x(4) + d[0], 1.45 + d[1]])))
            .to_vec();
        let dark = old.iter().filter(|l| **l < 0.5 * luma(wall)).count();
        assert!(dark >= 3, "a billow burnt out is soot, hiding the wall ({wall:?}) behind it: {old:?}");
    }

    #[test]
    fn view_depth_order_tracks_camera_direction_and_preserves_ties() {
        let eye = [7.0, -3.0, 2.0];
        let (mut keys, mut scratch, mut sorted) = (Vec::new(), Vec::new(), Vec::new());
        for forward in [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [0.6, 0.8, 0.0]] {
            let particles: Vec<_> = (0..1000)
                .map(|i| {
                    let d = [(i % 11) as f32 - 5.0, (i % 17) as f32 - 8.0, (i % 13) as f32 - 6.0];
                    EffectParticle::new(EffectSprite::Smoke, [0, 1, 2].map(|a| eye[a] + d[a]), 0.2, [1.0; 3])
                        .with_seed(i as f32)
                })
                .collect();
            let mut reference = particles.clone();
            let depth = |p: &EffectParticle| integra_math::vec::dot(integra_math::vec::sub(p.position, eye), forward);
            reference.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
            sort_particles(&particles, eye, forward, |_, _| true, &mut keys, &mut scratch, &mut sorted);
            assert_eq!(sorted, reference);
        }
    }
}
