//! **Simulated emitters**: particles that remember. A sprite emitter with `simulate` keeps its
//! particles between frames (a pool for each playing instance, [`Sims`]) and steps them at a fixed
//! rate ([`STEP`], `substeps` more for fast sparks), so they can do what a closed-form particle
//! cannot: meet the ground and bounce, skid, stick or die there, come to rest and glow out where
//! they lie, ride authored air (curl-noise turbulence, a vortex, a gust, a pull to a point or a
//! line), and on a hit or at their death spawn particles of another emitter of the same effect (a
//! splash where a drop lands, a puff where an ember strikes).
//!
//! **Where it plays.** Simulation is visual richness: only `identity` and `cosmetic` layers may
//! be simulated (`gameplay` never: a player must see the same thing everywhere), and only where
//! whoever plays says the renderer simulates ([`crate::Output::simulated`]: the compute tier, at
//! `High` and `Max`). Everywhere else the same emitter plays in closed form, as if it had no
//! `simulate` (its sparks pass through the ground), an emitter that only events spawn plays
//! nothing, and a layer marked `"without": "simulation"` stands in.
//!
//! **Still a function of the instance.** A pool is keyed by its effect's emitter and the
//! instance's seed, so a frame's re-submission continues it; it is stepped from the layer's start
//! at [`STEP`] (every particle's birth exactly the closed-form one's, its flight between hits
//! integrated exactly for constant forces, so a free particle is where the closed form puts it),
//! and a pool asked for an earlier age, or for one further ahead than any of its particles lives,
//! is started again from where the oldest that could be alive was born. So an instance at an age
//! looks the same however it was reached (a frame at a time, a replay, a tool's jump), given the
//! same ground. A pool not played for a frame is dropped ([`Sims::end_frame`]).
//!
//! **Budgets.** At most [`most_in_pool`] particles a pool, [`most_in_frame`] simulated a frame
//! (at `max` twice [`MOST_IN_POOL`] and [`MOST_IN_FRAME`], what they are at `high` and below;
//! past the frame's a pool is not stepped and draws as it was), and each event at most its `most` spawns
//! a step. What is drawn is counted like any particle (`crate::measure`), and `crate::peak` counts
//! what events may spawn at most.
//!
//! **The ground.** On the CPU (this module: the reference, and what a tool or a renderer without
//! the compute tier's simulation uses) particles collide with the instance's `ground` (a height
//! for a place, [`crate::Instance::ground`]; none: nothing to collide with); its normal is found
//! from it. The renderer's compute pass (`integra_render`'s `vfx_sim.rs`) runs this same step and
//! collides with the depth buffer too.

use std::collections::HashMap;

use integra_math::vec::{add, length, normalize_or, scale};
use serde::Deserialize;

use crate::expand::unknown;

/// Seconds a simulation step: the same at every frame rate.
pub const STEP: f32 = 1.0 / 60.0;
/// The most particles a pool holds at `high` and below (an emitter's `most` may say fewer): what
/// every effect is written to fit ([`most_in_pool`] at a quality).
pub const MOST_IN_POOL: usize = 2048;
/// The most particles simulated a frame at `high` and below, every pool together
/// ([`most_in_frame`] at a quality).
pub const MOST_IN_FRAME: usize = 16384;

/// The most particles a pool holds at `quality`: at `max` twice [`MOST_IN_POOL`], so a dense
/// effect's pool fills out there rather than being cut where `high` cuts it.
pub fn most_in_pool(quality: Quality) -> usize {
    if quality == Quality::Max { 2 * MOST_IN_POOL } else { MOST_IN_POOL }
}

/// The most particles simulated a frame at `quality`, every pool together: at `max` twice
/// [`MOST_IN_FRAME`]. The GPU's pool (`integra_render::vfx_sim::POOL`, 32768) holds that many.
pub fn most_in_frame(quality: Quality) -> usize {
    if quality == Quality::Max { 2 * MOST_IN_FRAME } else { MOST_IN_FRAME }
}
/// The most substeps a step.
pub const MOST_SUBSTEPS: u32 = 8;

// ---------------------------------------------------------------------------------------------
// The file.

/// `"simulate"`: a sprite emitter's particles kept and stepped (see the module docs). `{}` is
/// enough to simulate one (its closed-form motion, stepped); each part adds a behaviour.
#[derive(Deserialize, Debug, Clone, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SimulateFile {
    /// Meeting the scene: the ground (and, on the GPU, whatever the depth buffer holds).
    #[serde(default)]
    pub collide: Option<CollideFile>,
    /// Air that moves its particles: curl-noise turbulence, a vortex, a gust, a pull.
    #[serde(default)]
    pub flow: Vec<FlowFile>,
    /// Particles of another layer of this effect spawned where one of these hits.
    #[serde(default)]
    pub on_hit: Option<EventFile>,
    /// Particles of another layer of this effect spawned where one of these dies.
    #[serde(default)]
    pub on_death: Option<EventFile>,
    /// Steps a [`STEP`] is cut into (1..8): more for fast sparks that would skip through thin
    /// things.
    #[serde(default = "one")]
    pub substeps: u32,
}

/// How a simulated particle meets the scene.
#[derive(Deserialize, Debug, Clone)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CollideFile {
    /// What happens when it hits: `bounce` (the default), `stick` (it stays where it struck),
    /// `die` (it ends there; its `on_death` fires).
    #[serde(default)]
    pub hit: Option<String>,
    /// The share of its speed into the surface it bounces back with, 0..1.
    #[serde(default = "bounce")]
    pub bounce: f32,
    /// How much a hit, and sliding, slows it along the surface, 0..1 (1: it stops dead).
    #[serde(default = "friction")]
    pub friction: f32,
    /// Seconds it lies once it settles (slides or sticks): its curves held where they were for the
    /// first half of them, then run to their end (an ember on the ground glowing, then going out).
    /// Absent: it lives out its life.
    #[serde(default)]
    pub rest: Option<f32>,
    /// Whether it collides with what the renderer's depth buffer holds too (on the GPU, where
    /// the renderer simulates): walls, rocks, bodies. The ground is always met.
    #[serde(default = "yes")]
    pub depth: bool,
}

/// A field of air that moves simulated particles (lengths in the effect's frame, sized with the
/// layer): a particle with `drag` is carried towards the air's speed at that rate, one without
/// is moved by it outright.
#[derive(Deserialize, Debug, Clone)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum FlowFile {
    /// Divergence-free turbulence (the curl of a smooth noise): eddies `scale` metres across
    /// moving at about `strength` metres a second, changing `evolve` times a second.
    Curl {
        strength: f32,
        #[serde(default = "one_f")]
        scale: f32,
        #[serde(default)]
        evolve: f32,
    },
    /// Air turning about `axis` (in the effect's frame; default up) through `at`: `strength`
    /// metres a second at `radius`, slower inside it (a solid core) and outside it (as 1/r);
    /// `pull` metres a second drawn in towards the axis.
    Vortex {
        strength: f32,
        #[serde(default)]
        at: [f32; 3],
        #[serde(default = "up")]
        axis: [f32; 3],
        #[serde(default = "one_f")]
        radius: f32,
        #[serde(default)]
        pull: f32,
    },
    /// Wind along `direction` (the effect's frame) at `strength` metres a second, gusting
    /// `pulse` times a second between 0.4 and 1 of it (0: steady).
    Gust {
        strength: f32,
        direction: [f32; 3],
        #[serde(default)]
        pulse: f32,
    },
    /// A pull of `strength` metres a second squared towards `at` (or the nearest point of the
    /// line from `at` to `to`), weaker within `radius` of it.
    Attract {
        strength: f32,
        #[serde(default)]
        at: [f32; 3],
        #[serde(default)]
        to: Option<[f32; 3]>,
        #[serde(default = "one_f")]
        radius: f32,
    },
}

/// Particles of another layer spawned by an event.
#[derive(Deserialize, Debug, Clone)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EventFile {
    /// The layer of this effect spawned (a simulated sprite layer; named as this file names its
    /// layers). Its particles are born where the event was, its `velocity` from there (`normal`:
    /// off the surface hit), its `inherit` the share of this particle's velocity they carry.
    pub spawn: String,
    /// How many each event spawns.
    #[serde(default = "one")]
    pub count: u32,
    /// The chance each event spawns at all, 0..1.
    #[serde(default = "one_f")]
    pub chance: f32,
    /// The most it spawns a step, every particle's events together.
    #[serde(default = "most_events")]
    pub most: u32,
    /// The most times one particle's hits fire it (a bouncing spark's first few).
    #[serde(default = "most_hits")]
    pub hits: u32,
}

fn one() -> u32 {
    1
}
fn one_f() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn up() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}
fn bounce() -> f32 {
    0.3
}
fn friction() -> f32 {
    0.3
}
fn most_events() -> u32 {
    32
}
fn most_hits() -> u32 {
    1
}

// ---------------------------------------------------------------------------------------------
// Resolved.

/// What a simulated particle does when it hits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Bounce,
    Stick,
    Die,
}

/// The ways a collision may end (`collide.hit`).
pub const HITS: [(&str, &str); 3] = [
    ("bounce", "it bounces off by its `bounce`, slowed along the surface by its `friction`, and slides, then rests, once it no longer leaves it"),
    ("stick", "it stays where it struck"),
    ("die", "it ends where it struck (its `on_death` fires)"),
];

/// The kinds of flow (`flow[].kind`).
pub const FLOWS: [(&str, &str); 4] = [
    ("curl", "divergence-free turbulence: eddies `scale` m across at about `strength` m/s, changing `evolve` times a second"),
    ("vortex", "air turning about `axis` through `at`, `strength` m/s at `radius`, `pull` m/s in towards the axis"),
    ("gust", "wind along `direction` at `strength` m/s, gusting `pulse` times a second"),
    ("attract", "a pull of `strength` m/s² towards `at` (or the line from `at` to `to`), weaker within `radius`"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Collide {
    pub hit: Hit,
    pub bounce: f32,
    pub friction: f32,
    pub rest: Option<f32>,
    pub depth: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Flow {
    Curl { strength: f32, scale: f32, evolve: f32 },
    Vortex { strength: f32, at: [f32; 3], axis: [f32; 3], radius: f32, pull: f32 },
    Gust { strength: f32, direction: [f32; 3], pulse: f32 },
    Attract { strength: f32, at: [f32; 3], to: Option<[f32; 3]>, radius: f32 },
}

/// An event's spawn, its layer resolved to its place among the effect's layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// The layer spawned, as named (worked out: under the `use`s that brought it).
    pub name: String,
    pub layer: usize,
    pub count: u32,
    pub chance: f32,
    pub most: u32,
    pub hits: u32,
}

/// An emitter's simulation, resolved (`SimulateFile`).
#[derive(Clone, Debug, PartialEq)]
pub struct Sim {
    pub collide: Option<Collide>,
    pub flow: Vec<Flow>,
    pub on_hit: Option<Event>,
    pub on_death: Option<Event>,
    pub substeps: u32,
}

impl Sim {
    /// `file` resolved; its events' layers are found once the effect's layers are all read
    /// ([`Sim::link`]).
    pub fn read(file: SimulateFile) -> Result<Sim, String> {
        let collide = match file.collide {
            None => None,
            Some(c) => {
                let hit = match c.hit.as_deref().unwrap_or("bounce") {
                    "bounce" => Hit::Bounce,
                    "stick" => Hit::Stick,
                    "die" => Hit::Die,
                    other => return Err(format!("`simulate.collide.hit`: {}", unknown("hit", other, HITS.map(|h| h.0)))),
                };
                if !(0.0..=1.0).contains(&c.bounce) || !(0.0..=1.0).contains(&c.friction) {
                    return Err("`simulate.collide`: its `bounce` and `friction` are 0..1".into());
                }
                if c.rest.is_some_and(|r| !(r >= 0.0)) {
                    return Err("`simulate.collide.rest` is seconds, 0 or more".into());
                }
                Some(Collide { hit, bounce: c.bounce, friction: c.friction, rest: c.rest, depth: c.depth })
            }
        };
        let flow = file
            .flow
            .into_iter()
            .map(|f| match f {
                FlowFile::Curl { strength, scale, evolve } if scale > 0.0 => Ok(Flow::Curl { strength, scale, evolve }),
                FlowFile::Curl { .. } => Err("a `curl` flow's `scale` (metres) is above 0".to_string()),
                FlowFile::Vortex { strength, at, axis, radius, pull } if radius > 0.0 && length(axis) > 1e-6 => {
                    Ok(Flow::Vortex { strength, at, axis: normalize_or(axis, up()), radius, pull })
                }
                FlowFile::Vortex { .. } => Err("a `vortex` flow's `radius` is above 0 and its `axis` not nothing".to_string()),
                FlowFile::Gust { strength, direction, pulse } if length(direction) > 1e-6 && pulse >= 0.0 => {
                    Ok(Flow::Gust { strength, direction: normalize_or(direction, up()), pulse })
                }
                FlowFile::Gust { .. } => Err("a `gust` flow's `direction` is not nothing and its `pulse` 0 or more".to_string()),
                FlowFile::Attract { strength, at, to, radius } if radius > 0.0 => Ok(Flow::Attract { strength, at, to, radius }),
                FlowFile::Attract { .. } => Err("an `attract` flow's `radius` is above 0".to_string()),
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("`simulate.flow`: {e}"))?;
        let event = |e: Option<EventFile>, key: &str| -> Result<Option<Event>, String> {
            let Some(e) = e else { return Ok(None) };
            if !(0.0..=1.0).contains(&e.chance) {
                return Err(format!("`simulate.{key}.chance` is 0..1"));
            }
            Ok(Some(Event { name: e.spawn, layer: usize::MAX, count: e.count, chance: e.chance, most: e.most, hits: e.hits.max(1) }))
        };
        Ok(Sim {
            collide,
            flow,
            on_hit: event(file.on_hit, "on_hit")?,
            on_death: event(file.on_death, "on_death")?,
            substeps: file.substeps.clamp(1, MOST_SUBSTEPS),
        })
    }

    /// Its events' layers found among `names` (the effect's layers', in order), each a simulated
    /// sprite layer (`simulated(index)`).
    pub fn link(&mut self, names: &[&str], simulated: &dyn Fn(usize) -> bool) -> Result<(), String> {
        for (key, event) in [("on_hit", &mut self.on_hit), ("on_death", &mut self.on_death)] {
            let Some(event) = event else { continue };
            let index = names
                .iter()
                .position(|n| *n == event.name)
                .ok_or_else(|| format!("`simulate.{key}.spawn`: {}", unknown("layer", &event.name, names.iter().copied())))?;
            if !simulated(index) {
                return Err(format!(
                    "`simulate.{key}.spawn`: `{}` is not a simulated sprite layer (give it `\"simulate\": {{}}`): only a simulation spawns into it",
                    event.name
                ));
            }
            event.layer = index;
        }
        Ok(())
    }

    /// The events it fires.
    pub fn events(&self) -> impl Iterator<Item = (&'static str, &Event)> {
        [("on_hit", self.on_hit.as_ref()), ("on_death", self.on_death.as_ref())].into_iter().filter_map(|(k, e)| e.map(|e| (k, e)))
    }
}

// ---------------------------------------------------------------------------------------------
// The pools.

pub use integra_render::vfx_sim::{child, curl, fires, flight};
use integra_render::{VfxSimEvent, VfxSimLayer, VfxSimParticle};

/// A simulated particle as the CPU keeps it: the renderer's record, and where it was at each of
/// its last steps with how far it had travelled (a trail's), newest first.
#[derive(Clone, Debug)]
pub struct Kept {
    pub p: VfxSimParticle,
    pub past: Vec<([f32; 3], f32)>,
}

/// One instance's simulation: a pool for each of its effect's layers (empty for those not
/// simulated), each layer's record as it was last stepped, and the steps run.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Steps run: its particles are as they were at `tick · STEP` of the effect's age.
    pub tick: i64,
    pub pools: Vec<Vec<Kept>>,
    pub layers: Vec<Option<VfxSimLayer>>,
    /// Played since the last frame ended.
    pub(crate) seen: bool,
}

/// Every playing instance's simulation, kept between frames (in [`crate::Output`]).
#[derive(Default)]
pub struct Sims {
    pub(crate) runs: HashMap<(usize, u64), Run>,
    /// Simulations stepped on the GPU, the pool's free ranges, and what this frame hands it.
    pub(crate) gpu_runs: HashMap<(usize, u64), GpuRun>,
    pub(crate) free: Free,
    pub(crate) gpu: GpuFrame,
    /// Frames ended (`VfxSimFrame::serial`).
    pub(crate) serial: u64,
    /// Particles stepped this frame, every run together.
    pub(crate) stepped: usize,
    /// Events dropped this frame past their caps, and runs not stepped past the frame's budget.
    pub dropped: u32,
    pub skipped: u32,
}

impl Sims {
    /// The frame is over: a run not played in it is dropped (played again, it is replayed).
    pub fn end_frame(&mut self) {
        self.end_gpu_frame();
        self.runs.retain(|_, run| std::mem::take(&mut run.seen));
        self.stepped = 0;
        self.dropped = 0;
        self.skipped = 0;
    }

    /// How many runs are kept, and their particles.
    pub fn count(&self) -> (usize, usize) {
        (self.runs.len(), self.runs.values().map(|r| r.pools.iter().map(Vec::len).sum::<usize>()).sum())
    }

    /// Forget everything.
    pub fn clear(&mut self) {
        self.runs.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// Playing.

use crate::eval::{Instance, Placed, Quality, Seen, birth, hash, in_frame, seed32, spawned_in};
use crate::inputs::Values;
use crate::library::{Direction, Effect, Emitter, Layer, ShapeKind, What};

/// The key of `instance`'s run of `effect`.
fn key(effect: &Effect, instance: &Instance) -> (usize, u64) {
    (effect as *const Effect as usize, instance.seed)
}

/// The salt of the layer at `index` (as `crate::play` salts it).
fn salt(index: usize) -> u64 {
    index as u64 * 0x1_0000
}

/// How long back a run must start to hold every particle that could be alive: the longest a
/// simulated particle lives, resting included, over a chain of events.
fn reach(effect: &Effect) -> f32 {
    let mut most = 0.0f32;
    let mut chain = 0.0f32;
    for layer in &effect.layers {
        if let What::Sprites(e) = &layer.what
            && let Some(sim) = &e.sim
        {
            let lives = e.life.most + sim.collide.as_ref().and_then(|c| c.rest).unwrap_or(0.0);
            most = most.max(lives);
            chain += lives;
        }
    }
    chain.min(most * 2.0) + 0.25
}

/// A flow placed in the world: its places and directions in the world, its lengths and speeds
/// sized by the layer (`s`), from the layer's place `origin`.
fn placed_flow(flow: &Flow, origin: [f32; 3], basis: &[[f32; 3]; 3], s: f32) -> [[f32; 4]; 3] {
    let at = |v: [f32; 3]| add(origin, scale(in_frame(basis, v), s));
    let way = |v: [f32; 3]| normalize_or(in_frame(basis, v), basis[1]);
    match *flow {
        Flow::Curl { strength, scale: size, evolve } => VfxSimLayer::curl(strength * s, size * s, evolve),
        Flow::Vortex { strength, at: c, axis, radius, pull } => VfxSimLayer::vortex(strength * s, at(c), way(axis), radius * s, pull * s),
        Flow::Gust { strength, direction, pulse } => VfxSimLayer::gust(scale(way(direction), strength * s), pulse),
        Flow::Attract { strength, at: a, to, radius } => VfxSimLayer::attract(strength * s, at(a), at(to.unwrap_or(a)), radius * s),
    }
}

/// The record of the simulated emitter `e` of the layer at `index` as `instance` plays it (its
/// events naming layers by their place in the effect), its layer `s` times its size, its place
/// `origin`.
pub(crate) fn record(instance: &Instance, basis: &[[f32; 3]; 3], index: usize, e: &Emitter, sim: &Sim, s: f32, origin: [f32; 3]) -> VfxSimLayer {
    let mut r = VfxSimLayer::new(crate::eval::gravity(e, instance.wind), e.drag, s);
    r.substeps = sim.substeps;
    if let Some(c) = &sim.collide {
        r.hit = match c.hit {
            Hit::Bounce => VfxSimLayer::BOUNCE,
            Hit::Stick => VfxSimLayer::STICK,
            Hit::Die => VfxSimLayer::DIE,
        };
        (r.bounce, r.friction, r.rest, r.depth) = (c.bounce, c.friction, c.rest.unwrap_or(-1.0), c.depth as u32);
    }
    // Its closed-form wander becomes turbulence it rides (eddies its reach across, as fast).
    if e.turbulence[0] > 0.0 {
        let [reach, rate] = e.turbulence;
        r.with_flow(VfxSimLayer::curl(reach * rate.max(0.01) * std::f32::consts::TAU * 0.5 * s, (reach * 4.0).max(0.2) * s, rate * 0.5));
    }
    if e.curl[0] > 0.0 {
        r.with_flow(VfxSimLayer::curl(e.curl[0] * s, e.curl[1] * s, e.curl[2]));
    }
    for flow in &sim.flow {
        r.with_flow(placed_flow(flow, origin, basis, s));
    }
    let spec = |e: &Option<Event>| e.as_ref().map_or([VfxSimLayer::NONE, 0, 0, 0], |e| [e.layer as u32, e.count, e.most, e.hits]);
    (r.on_hit, r.on_death) = (spec(&sim.on_hit), spec(&sim.on_death));
    r.chance = [sim.on_hit.as_ref().map_or(0.0, |e| e.chance), sim.on_death.as_ref().map_or(0.0, |e| e.chance)];
    r.seed = seed32(instance.seed, salt(index));
    // How a child of it is born where an event spawns it.
    r.shape = match (e.shape, e.surface) {
        (ShapeKind::Sphere, true) => VfxSimLayer::SURFACE,
        (ShapeKind::Sphere, false) => VfxSimLayer::SPHERE,
        _ => VfxSimLayer::POINT,
    };
    r.radius = e.radius * s;
    r.speed = [e.speed.least * s, e.speed.most * s];
    r.life = [e.life.least, e.life.most];
    (r.kind, r.direction) = match e.direction {
        Direction::Outward => (VfxSimLayer::OUTWARD, basis[1]),
        Direction::Random => (VfxSimLayer::RANDOM, basis[1]),
        Direction::Frame(d) => (VfxSimLayer::FRAME, normalize_or(in_frame(basis, d), basis[1])),
        Direction::Normal => (VfxSimLayer::NORMAL, basis[1]),
    };
    r.up = basis[1];
    r.spread = e.spread;
    r.inherit = e.inherit;
    r
}

/// A simulated emitter of `effect` at `index`, as `instance` plays it at `quality`.
struct Played<'a> {
    index: usize,
    layer: &'a Layer,
    e: &'a Emitter,
    scale: f32,
    intensity: f32,
    offset: [f32; 3],
    /// Its burst and its rate, thinned to what is there at this quality.
    burst: u32,
    rate: f32,
    /// When its window closes.
    end: f32,
    record: VfxSimLayer,
    most: usize,
}

/// The simulated emitter at `index` of `effect` (its `layer`) as `instance` plays it at
/// `quality`, its inputs `values` (`crate::eval::placed`); none if it is no simulated emitter or
/// nothing of it is there.
fn played<'a>(
    effect: &'a Effect,
    instance: &Instance,
    quality: Quality,
    basis: &[[f32; 3]; 3],
    values: &Values,
    index: usize,
    layer: &'a Layer,
) -> Option<Played<'a>> {
    let What::Sprites(e) = &layer.what else { return None };
    let sim = e.sim.as_deref()?;
    let (present, _) = layer.role.shares(quality, 1.0);
    if present <= 0.0 {
        return None;
    }
    let placed = crate::eval::placed(instance, layer, basis, values);
    if layer.driven.is_some() && !(placed.scale > 0.0 && placed.intensity > 0.0) {
        return None;
    }
    let s = placed.scale;
    let burst = if present < 1.0 { (e.burst as f32 * present - 1e-3).ceil().max(0.0) as u32 } else { e.burst };
    let rate = (e.rate * placed.rate + e.per_metre * length(instance.velocity)) * present.min(1.0);
    let offset = placed.offset;
    let record = record(instance, basis, index, e, sim, s, add(instance.origin, offset));
    let most = if e.most > 0 { (e.most as usize).min(most_in_pool(quality)) } else { most_in_pool(quality) };
    let end = layer.end.min(effect.duration).min(instance.until);
    Some(Played { index, layer, e, scale: s, intensity: placed.intensity, offset, burst, rate, end, record, most })
}

/// `instance`'s run of `effect`, stepped to its age (taken out of `sims`: [`keep`] puts it back).
pub(crate) fn advance(effect: &Effect, instance: &Instance, quality: Quality, basis: &[[f32; 3]; 3], on_gpu: &[bool], sims: &mut Sims) -> Option<Run> {
    let mut run = sims.runs.remove(&key(effect, instance)).unwrap_or_default();
    run.seen = true;
    let values = Values::of(&effect.inputs, &instance.inputs);
    let played: Vec<Played> = effect
        .layers
        .iter()
        .enumerate()
        .filter(|(index, l)| l.at(quality) && !on_gpu[*index])
        .filter_map(|(index, layer)| played(effect, instance, quality, basis, &values, index, layer))
        .collect();
    if run.pools.len() != effect.layers.len() {
        run.pools = vec![Vec::new(); effect.layers.len()];
        run.tick = i64::MIN;
    }
    run.layers = vec![None; effect.layers.len()];
    for p in &played {
        run.layers[p.index] = Some(p.record);
    }
    if played.is_empty() {
        return Some(run);
    }
    let nothing = |_: f32, _: f32| f32::NEG_INFINITY;
    let ground: &dyn Fn(f32, f32) -> f32 = instance.ground.unwrap_or(&nothing);
    let target = (instance.age / STEP).floor() as i64;
    let first = (played.iter().map(|p| p.layer.start).fold(f32::INFINITY, f32::min) / STEP).floor() as i64;
    let back = (reach(effect) / STEP).ceil() as i64;
    // Asked for an earlier age, or one further on than anything lives: started again from where
    // the oldest particle that could be alive was born.
    if run.tick == i64::MIN || run.tick > target || target - run.tick > back {
        run.pools.iter_mut().for_each(Vec::clear);
        run.tick = first.max(target - back);
    }
    let mut events: Vec<VfxSimEvent> = Vec::new();
    while run.tick < target {
        let alive: usize = run.pools.iter().map(Vec::len).sum();
        if sims.stepped + alive > most_in_frame(quality) {
            // Over the frame's budget: drawn as it was.
            sims.skipped += 1;
            break;
        }
        let t0 = run.tick as f32 * STEP;
        let t1 = t0 + STEP;
        let mut children: Vec<(usize, VfxSimEvent, u32)> = Vec::new();
        for p in &played {
            let pool = &mut run.pools[p.index];
            spawn(instance, basis, p, t0, t1, pool, &mut sims.dropped);
            let past = p.e.trail.as_ref().map_or(0, |t| ((t.length / STEP).ceil() as usize + 2).min(64));
            events.clear();
            pool.retain_mut(|k| {
                let from = t0.max(k.p.born);
                let lives = integra_render::vfx_sim::step(&p.record, &mut k.p, from, t1, ground, &mut events);
                if lives && past > 0 {
                    k.past.insert(0, (k.p.position, k.p.travelled));
                    k.past.truncate(past);
                }
                lives
            });
            sims.stepped += pool.len();
            // Its events, each to its cap a step.
            let mut fired = [0u32; 2];
            for event in &events {
                if !fires(&p.record, event) {
                    continue;
                }
                let [layer, count, most, _] = if event.hit { p.record.on_hit } else { p.record.on_death };
                for j in 0..count {
                    let fired = &mut fired[event.hit as usize];
                    if *fired >= most {
                        sims.dropped += 1;
                        continue;
                    }
                    *fired += 1;
                    children.push((layer as usize, *event, j));
                }
            }
        }
        // What the events spawned, born at the step's end where they fired.
        for (layer, event, j) in children {
            let Some(p) = played.iter().find(|p| p.index == layer) else { continue };
            let pool = &mut run.pools[layer];
            if pool.len() >= p.most {
                sims.dropped += 1;
                continue;
            }
            pool.push(Kept { p: child(&p.record, &event, j, t1, ground), past: Vec::new() });
        }
        run.tick += 1;
    }
    Some(run)
}

/// The particles of `p` born from `t0` until `t1`, as the closed form spawns them (each stepped
/// from its own birth by the step that follows).
fn spawn(instance: &Instance, basis: &[[f32; 3]; 3], p: &Played, t0: f32, t1: f32, pool: &mut Vec<Kept>, dropped: &mut u32) {
    let start = p.layer.start;
    let mut births: Vec<(u64, f32)> = Vec::new();
    if p.burst > 0 && start >= t0 && start < t1 && start <= p.end {
        births.extend((0..p.burst as u64).map(|i| (i, start)));
    }
    if p.rate > 0.0 && t1 > start {
        let from = spawned_in(t0 - start, p.rate);
        let to = spawned_in(t1 - start, p.rate);
        // As the closed form spawns them: every spawn whose turn came before the window closed (of
        // a rate past counting, as many as fill any pool).
        let last = spawned_in(p.end - start, p.rate).min(from + 100_000);
        for k in from.saturating_sub(1)..=to.min(last) {
            let born = start + (k as f32 + hash(instance.seed, salt(p.index) + 7, k)) / p.rate;
            if born >= t0 && born < t1 {
                births.push((1_000_000 + k, born));
            }
        }
    }
    for (id, born) in births {
        if pool.len() >= p.most {
            *dropped += 1;
            continue;
        }
        let Some(origin) = instance.was((instance.age - born).max(0.0)) else { continue };
        let home = add(origin, p.offset);
        let h = |k: u64| crate::eval::roll(instance.seed, salt(p.index), id, p.e, p.burst, k);
        let (spot, v0) = birth(instance, p.e, basis, p.scale, &h, None, (instance.age - born).max(0.0));
        let rolls = [h(2), h(17), h(18), h(19), h(20), h(21)];
        pool.push(Kept { p: VfxSimParticle::new(id as u32, born, p.e.life.pick(h(1)), add(home, spot), v0, rolls), past: Vec::new() });
    }
}

/// Put `run` back for the next frame.
pub(crate) fn keep(effect: &Effect, instance: &Instance, run: Run, sims: &mut Sims) {
    sims.runs.insert(key(effect, instance), run);
}

/// Draw the simulated layer at `index` of `run` as `instance` is at its age: each particle where
/// its last step left it, carried on to the age as a step would carry it, through the closed
/// form's own drawing (`crate::eval::draw`, its randomness the rolls of its birth), thinned to `keep`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(instance: &Instance, index: usize, e: &Emitter, placed: &Placed, keep: f32, run: &Run, out: &mut crate::Output) {
    let (Some(pool), Some(Some(record))) = (run.pools.get(index), run.layers.get(index)) else { return };
    if e.held && instance.age > instance.until {
        return;
    }
    let at = run.tick as f32 * STEP;
    let rem = (instance.age - at).max(0.0);
    for k in pool {
        let q = &k.p;
        let rolls = q.rolls;
        let h = |n: u64| match n {
            2 => rolls[0],
            17 => rolls[1],
            18 => rolls[2],
            19 => rolls[3],
            20 => rolls[4],
            21 => rolls[5],
            _ => 0.0,
        };
        if keep < 1.0 && rolls[0] >= keep {
            continue;
        }
        let a = instance.age - q.born;
        if a < 0.0 || a > q.ends() {
            continue;
        }
        // Carried on from its last step to the age (on a surface, by its velocity alone).
        let (mut p, velocity) = match q.state() {
            VfxSimParticle::FLYING => {
                let (u, pull) = integra_render::vfx_sim::air(record, q.position, at);
                flight(q.position, q.velocity, record.gravity, record.drag, u, pull, rem)
            }
            VfxSimParticle::SLIDING => (add(q.position, scale(q.velocity, rem)), q.velocity),
            _ => (q.position, [0.0; 3]),
        };
        // Never under the ground.
        if let Some(ground) = instance.ground {
            let floor = ground(p[0], p[2]);
            if floor.is_finite() && (p[1] < floor || q.state() == VfxSimParticle::SLIDING) {
                p[1] = floor;
            }
        }
        // Its past: where its last steps left it, newest first.
        let path = |then: f32| -> Option<([f32; 3], f32)> {
            let back = (at - (q.born + then)) / STEP;
            if back <= 0.0 {
                return Some((p, q.travelled));
            }
            let i = back.floor() as usize;
            let f = back - i as f32;
            let (a0, b0) = *k.past.get(i)?;
            let (a1, b1) = k.past.get(i + 1).copied().unwrap_or((a0, b0));
            Some((add(scale(a0, 1.0 - f), scale(a1, f)), b0 + (b1 - b0) * f))
        };
        crate::eval::draw(e, placed, keep, &h, Seen { p, velocity, a, u: q.u(a), path: &path }, out);
    }
}

// ---------------------------------------------------------------------------------------------
// On the GPU.

use integra_render::vfx_sim::{BLOCK, GROUND_CELLS, MAX_STEPS, POOL};
use integra_render::{VfxRow, VfxSimFrame, VfxSimLook};

/// One instance's simulation on the GPU: each simulated layer's range of the pool and how many
/// it has spawned into it, and the steps run (the particles are the GPU's).
#[derive(Clone, Debug, Default)]
pub(crate) struct GpuRun {
    tick: i64,
    ranges: Vec<Option<[u32; 2]>>,
    spawned: Vec<u64>,
    seen: bool,
}

/// What a frame hands the GPU (`integra_render::VfxSimFrame`), made as instances are played.
#[derive(Default)]
pub(crate) struct GpuFrame {
    layers: Vec<VfxSimLayer>,
    looks: Vec<VfxSimLook>,
    rows: Vec<VfxRow>,
    heights: Vec<f32>,
    births: Vec<(u32, VfxSimParticle)>,
    clears: Vec<[u32; 2]>,
    steps: u32,
}

/// The pool's free ranges, `[first, count]` in slots, each a whole number of blocks.
#[derive(Debug)]
pub(crate) struct Free(Vec<[u32; 2]>);

impl Default for Free {
    fn default() -> Free {
        Free(vec![[0, POOL]])
    }
}

impl Free {
    fn take(&mut self, count: u32) -> Option<u32> {
        let count = count.div_ceil(BLOCK) * BLOCK;
        let i = self.0.iter().position(|r| r[1] >= count)?;
        let first = self.0[i][0];
        self.0[i] = [first + count, self.0[i][1] - count];
        if self.0[i][1] == 0 {
            self.0.remove(i);
        }
        Some(first)
    }

    fn give(&mut self, range: [u32; 2]) {
        self.0.push(range);
        self.0.sort_by_key(|r| r[0]);
        let mut merged: Vec<[u32; 2]> = Vec::new();
        for r in self.0.drain(..) {
            match merged.last_mut() {
                Some(last) if last[0] + last[1] == r[0] => last[1] += r[1],
                _ => merged.push(r),
            }
        }
        self.0 = merged;
    }
}

impl Sims {
    /// What this frame hands the GPU (`Output::vfx`).
    pub fn frame(&self) -> VfxSimFrame<'_> {
        let f = &self.gpu;
        VfxSimFrame {
            layers: &f.layers,
            looks: &f.looks,
            rows: &f.rows,
            heights: &f.heights,
            births: &f.births,
            clears: &f.clears,
            steps: f.steps,
            dt: STEP,
            serial: self.serial,
        }
    }

    /// The frame is over on the GPU's side: what it was handed forgotten, a run not played freed.
    pub(crate) fn end_gpu_frame(&mut self) {
        self.serial += 1;
        self.gpu = GpuFrame::default();
        let free = &mut self.free;
        self.gpu_runs.retain(|_, run| {
            if std::mem::take(&mut run.seen) {
                return true;
            }
            for range in run.ranges.iter().flatten() {
                free.give(*range);
            }
            false
        });
    }
}

/// Which simulated layers of `effect` are stepped and drawn on the GPU: procedural sprites (not
/// effect sprites nor flipbooks) with no trail, and none whose events cross to or from a layer
/// that is not (an event's parent and child are stepped together).
pub(crate) fn gpu_layers(effect: &Effect) -> Vec<bool> {
    let mut on: Vec<bool> = effect
        .layers
        .iter()
        .map(|l| matches!(&l.what, What::Sprites(e) if e.sim.is_some() && e.distort.is_none() && matches!(e.look, crate::library::Look::Particle(_) | crate::library::Look::Book { liquid: false, .. })))
        .collect();
    loop {
        let mut changed = false;
        for (i, l) in effect.layers.iter().enumerate() {
            let What::Sprites(e) = &l.what else { continue };
            let Some(sim) = &e.sim else { continue };
            for (_, ev) in sim.events() {
                if on[i] != on[ev.layer] {
                    (on[i], on[ev.layer]) = (false, false);
                    changed = true;
                }
            }
        }
        if !changed {
            return on;
        }
    }
}

/// The most of a simulated layer alive at once: its own spawns, or what the events into it may spawn.
fn capacity(effect: &Effect, index: usize, layer: &Layer, e: &Emitter, sim_most: usize) -> u32 {
    let own = crate::lint::alive_of(effect, layer, e);
    let spawned: f32 = effect
        .layers
        .iter()
        .filter_map(|l| match &l.what {
            What::Sprites(p) => p.sim.as_ref().map(|s| (l, p, s)),
            _ => None,
        })
        .flat_map(|(l, p, s)| s.events().filter(|(_, ev)| ev.layer == index).map(move |(k, ev)| (l, p, k, ev)))
        .map(|(l, p, k, ev)| {
            let hits = if k == "on_hit" { ev.hits as f32 } else { 1.0 };
            crate::lint::alive_of(effect, l, p) * hits * ev.count as f32 * ev.chance
        })
        .sum();
    let rest = e.sim.as_ref().and_then(|s| s.collide.as_ref()?.rest).unwrap_or(0.0);
    let lives = (e.life.most + rest) / e.life.most.max(1e-3);
    ((own + spawned) * lives.min(3.0) * 1.15 + 8.0).min(sim_most as f32) as u32
}

/// About how many of `p` are alive at `age` (`capacity` at most): its burst and rate as the closed
/// form spawns them over its longest life (resting included), or, spawned by events, half its range
/// while what spawns it may be alive. What the fill budget and the cost weigh it by.
fn alive_now(effect: &Effect, p: &Played, age: f32, capacity: u32) -> f32 {
    let e = p.e;
    let lives = e.life.most + e.sim.as_ref().and_then(|s| s.collide.as_ref()?.rest).unwrap_or(0.0);
    let t = age - p.layer.start;
    if t < 0.0 {
        return 0.0;
    }
    let own = if p.burst > 0 || p.rate > 0.0 {
        let burst = if t <= lives { p.burst as f32 } else { 0.0 };
        let spawning = t.min(p.end - p.layer.start).max(0.0);
        let rate = p.rate * (spawning - (t - lives).max(0.0)).max(0.0);
        burst + rate
    } else if t <= reach(effect) {
        capacity as f32 * 0.5
    } else {
        0.0
    };
    own.min(capacity as f32)
}

/// `instance`'s simulation of `effect` handed to the GPU for this frame: its ranges of the pool
/// (taken when it starts, cleared when it starts again), the particles born over its steps (each
/// into its slot), its layers' records with their steps, how each is drawn, its ground's grid.
pub(crate) fn hand_over(effect: &Effect, instance: &Instance, quality: Quality, basis: &[[f32; 3]; 3], on: &[bool], sims: &mut Sims) {
    let key = key(effect, instance);
    let mut run = sims.gpu_runs.remove(&key).unwrap_or_default();
    run.seen = true;
    if run.ranges.len() != effect.layers.len() {
        for range in run.ranges.iter().flatten() {
            sims.free.give(*range);
        }
        run = GpuRun { tick: i64::MIN, ranges: vec![None; effect.layers.len()], spawned: vec![0; effect.layers.len()], seen: true };
    }
    let values = Values::of(&effect.inputs, &instance.inputs);
    let played: Vec<Played> = effect
        .layers
        .iter()
        .enumerate()
        .filter(|(index, l)| l.at(quality) && on[*index])
        .filter_map(|(index, layer)| played(effect, instance, quality, basis, &values, index, layer))
        .collect();
    // Its ranges: taken once (none left: it is not simulated this frame).
    for p in &played {
        if run.ranges[p.index].is_none() {
            let count = capacity(effect, p.index, p.layer, p.e, p.most).max(BLOCK);
            let Some(first) = sims.free.take(count) else {
                sims.skipped += 1;
                sims.gpu_runs.insert(key, run);
                return;
            };
            run.ranges[p.index] = Some([first, count.div_ceil(BLOCK) * BLOCK]);
            sims.gpu.clears.push([first, count.div_ceil(BLOCK) * BLOCK]);
            run.tick = i64::MIN;
        }
    }
    let target = (instance.age / STEP).floor() as i64;
    let first = (played.iter().map(|p| p.layer.start).fold(f32::INFINITY, f32::min) / STEP).floor() as i64;
    let back = (reach(effect) / STEP).ceil() as i64;
    if run.tick == i64::MIN || run.tick > target || target - run.tick > back {
        for range in run.ranges.iter().flatten() {
            sims.gpu.clears.push(*range);
        }
        run.spawned.iter_mut().for_each(|n| *n = 0);
        run.tick = first.max(target - back);
    }
    let steps = (target - run.tick).clamp(0, MAX_STEPS as i64);
    let start = run.tick as f32 * STEP;
    // Its births over these steps, each into the next slot of its range's ring.
    let mut born: Vec<Kept> = Vec::new();
    for p in &played {
        let Some([first_slot, count]) = run.ranges[p.index] else { continue };
        for k in 0..steps {
            let t0 = start + k as f32 * STEP;
            born.clear();
            spawn(instance, basis, p, t0, t0 + STEP, &mut born, &mut sims.dropped);
            for b in born.drain(..) {
                let slot = first_slot + (run.spawned[p.index] % count as u64) as u32;
                run.spawned[p.index] += 1;
                sims.gpu.births.push((slot, b.p));
            }
        }
    }
    // Its ground: a grid of heights round it, as far as its particles fly.
    let reach_m = played.iter().map(|p| p.e.speed.most * p.scale * p.e.life.most.min(2.0) + p.e.radius * p.scale).fold(2.0f32, f32::max).min(40.0);
    let n = GROUND_CELLS;
    let cell = 2.0 * reach_m / (n - 1) as f32;
    let (x0, z0) = (instance.origin[0] - reach_m, instance.origin[2] - reach_m);
    let ground_at = sims.gpu.heights.len() as u32;
    let grid = match instance.ground {
        Some(ground) => {
            for iz in 0..n {
                for ix in 0..n {
                    let h = ground(x0 + ix as f32 * cell, z0 + iz as f32 * cell);
                    sims.gpu.heights.push(if h.is_finite() { h } else { -1e30 });
                }
            }
            [x0, z0, cell, n as f32]
        }
        None => [0.0; 4],
    };
    // Its layers, their events naming the frame's layers.
    let base = sims.gpu.layers.len() as u32;
    let frame_index = |index: u32| played.iter().position(|p| p.index as u32 == index).map_or(VfxSimLayer::NONE, |i| base + i as u32);
    let age = instance.age;
    let at = (run.tick + steps) as f32 * STEP;
    for p in &played {
        let Some([first_slot, count]) = run.ranges[p.index] else { continue };
        let mut r = p.record;
        (r.first, r.capacity, r.start, r.steps) = (first_slot, count, start, steps as u32);
        (r.ground, r.ground_at) = (grid, ground_at);
        for spec in [&mut r.on_hit, &mut r.on_death] {
            if spec[0] != VfxSimLayer::NONE {
                spec[0] = frame_index(spec[0]);
            }
        }
        sims.gpu.layers.push(r);
        let e = p.e;
        let rows = sims.gpu.rows.len() as u32;
        sims.gpu.rows.push(std::array::from_fn(|i| {
            let u = i as f32 / (integra_render::VFX_ROW - 1) as f32;
            [e.size.at(u), e.alpha.at(u), e.glow.at(u), e.eaten(u)]
        }));
        sims.gpu.rows.push(std::array::from_fn(|i| {
            let c = e.color.at_with(i as f32 / (integra_render::VFX_ROW - 1) as f32, &values.colors);
            [c[0], c[1], c[2], 1.0]
        }));
        let (_, drawn) = p.layer.role.shares(quality, instance.keep);
        let (present, _) = p.layer.role.shares(quality, 1.0);
        let held = e.held && age > instance.until;
        let mut look = VfxSimLook { soft: -1.0, fps: -1.0, ..bytemuck::Zeroable::zeroed() };
        match e.look {
            crate::library::Look::Particle(kind) => look.sprite = kind as u32,
            crate::library::Look::Book { book, frames, looped, ramp, liquid: _ } => {
                (look.kind, look.book, look.ramp, look.lit) = (VfxSimLook::SPRITES, book, ramp as f32, e.lit);
                (look.fps, look.frame_span) = match e.frames {
                    crate::library::Frames::Life => (-1.0, if looped { frames as f32 } else { (frames - 1) as f32 }),
                    crate::library::Frames::Rate(fps) => (fps, if looped { frames as f32 } else { 0.0 }),
                };
                look.soft = e.soft.map_or(-1.0, |soft| soft * p.scale);
            }
            _ => {}
        }
        // A trail is drawn on the GPU as a streak along its flight, as long as it.
        let streak = e.trail.as_ref().map_or(0.0, |t| t.length * 0.45);
        // What the order and the budget weigh: about how many are alive, where, how big.
        let shown: Vec<f32> = (0..16).map(|i| i as f32 / 15.0).filter(|u| e.alpha.at(*u) > 0.0).map(|u| e.size.at(u)).collect();
        let size_mean = shown.iter().sum::<f32>() / shown.len().max(1) as f32 * 0.5 * (e.size_random.least + e.size_random.most) * p.scale;
        let alive = alive_now(effect, p, age, count);
        sims.gpu.looks.push(VfxSimLook {
            out: 0,
            kind: look.kind,
            book: look.book,
            fps: look.fps,
            frame_span: look.frame_span,
            ramp: look.ramp,
            lit: look.lit,
            soft: look.soft,
            count: alive,
            pad: [0.0; 2],
            centre: add(instance.origin, p.offset),
            size_mean,
            age,
            at,
            keep: if held { 0.0 } else { (drawn / present).clamp(0.0, 1.0) },
            intensity: p.intensity,
            sprite: look.sprite,
            flat: e.flat as u32,
            stretch: e.stretch.max(streak),
            param: e.param.unwrap_or(-1.0),
            size_random: [e.size_random.least, e.size_random.most],
            spin: [e.spin.least, e.spin.most],
            spin_rate: [e.spin_rate.least, e.spin_rate.most],
            scale: p.scale,
            curves: rows,
            colors: rows + 1,
        });
    }
    sims.gpu.steps = sims.gpu.steps.max(steps as u32);
    run.tick += steps;
    sims.gpu_runs.insert(key, run);
}

// ---------------------------------------------------------------------------------------------
// Lint.

use crate::format::{Role, Without};
use crate::lint::Severity;

/// What is likely wrong with `effect`'s simulated layers, found from the data (`crate::lint`).
pub(crate) fn lint(effect: &Effect, find: &mut dyn FnMut(Severity, &'static str, Option<&Layer>, String)) {
    let warn = Severity::Warn;
    let note = Severity::Note;
    let sims: Vec<(usize, &Layer, &Emitter, &Sim)> = effect
        .layers
        .iter()
        .enumerate()
        .filter_map(|(i, l)| match &l.what {
            What::Sprites(e) => e.sim.as_deref().map(|s| (i, l, &**e, s)),
            _ => None,
        })
        .collect();
    let spawned_by = |index: usize| sims.iter().filter(|(_, _, _, s)| s.events().any(|(_, ev)| ev.layer == index)).count();
    for &(index, layer, e, sim) in &sims {
        let own = e.burst > 0 || e.rate > 0.0 || e.per_metre > 0.0;
        // Nothing spawns it: neither its own spawn nor an event.
        if !own && spawned_by(index) == 0 {
            find(
                warn,
                "never-spawned",
                Some(layer),
                "it spawns nothing of its own (no `spawn`) and no event of a simulated layer spawns it (`simulate.on_hit` or \
                 `on_death` naming it): it never draws anything. Give it a `spawn`, or name it in another layer's event."
                    .into(),
            );
        }
        // Spawned only by events, which only a simulation fires: a hole where nothing simulates.
        if !own && spawned_by(index) > 0 && layer.role.highest() != Role::Cosmetic {
            let stood_in = effect.layers.iter().any(|o| o.without == Some(Without::Simulation) && o.start < layer.end && layer.start < o.end);
            if !stood_in {
                find(
                    warn,
                    "simulation-no-stand-in",
                    Some(layer),
                    "only a simulation's events spawn it, and simulations play only where the renderer has the compute tier at \
                     `high` and `max`: at `low` and `medium` (and on WebGL) nothing is drawn in its place. Put a layer beside it \
                     marked `\"without\": \"simulation\"` (a stateless burst where the events would be), or make it `cosmetic` if \
                     the effect reads without it."
                        .into(),
                );
            }
        }
        // Events that can never fire.
        if let Some(ev) = &sim.on_hit
            && sim.collide.is_none()
        {
            find(
                warn,
                "event-never-fires",
                Some(layer),
                format!(
                    "its `on_hit` (spawning `{}`) never fires: it has no `simulate.collide`, so it never hits anything. Give it \
                     `\"collide\": {{}}` (it bounces off the ground), or spawn on `on_death`.",
                    ev.name
                ),
            );
        }
        for (key, ev) in sim.events() {
            if ev.count == 0 || ev.chance <= 0.0 || ev.most == 0 {
                find(
                    warn,
                    "event-never-fires",
                    Some(layer),
                    format!("its `{key}` spawns nothing: its `count`, `chance` or `most` is 0. Remove it or give it one."),
                );
            }
        }
        // Spawns that feed themselves: every generation spawns the next until the caps cut it.
        for (key, ev) in sim.events() {
            let mut seen = vec![false; effect.layers.len()];
            let mut at = vec![ev.layer];
            let mut cycle = false;
            while let Some(i) = at.pop() {
                if i == index {
                    cycle = true;
                    break;
                }
                if std::mem::replace(&mut seen[i], true) {
                    continue;
                }
                if let What::Sprites(child) = &effect.layers[i].what
                    && let Some(s) = &child.sim
                {
                    at.extend(s.events().map(|(_, e)| e.layer));
                }
            }
            if cycle {
                find(
                    warn,
                    "runaway-spawn",
                    Some(layer),
                    format!(
                        "its `{key}` spawns `{}`, whose events spawn this layer again: every generation spawns the next until the \
                         caps (`most`, {MOST_IN_POOL} a pool at `high`, twice that at `max`) cut it off, a storm of particles at the \
                         budget's edge. Break the chain.",
                        ev.name
                    ),
                );
            }
        }
        // More spawned a step than the cap lets through.
        for (key, ev) in sim.events() {
            let parents = crate::lint::alive_of(effect, layer, e);
            let hits = if key == "on_hit" { ev.hits as f32 } else { 1.0 };
            let at_most = parents * hits * ev.count as f32 * ev.chance;
            if at_most > MOST_IN_POOL as f32 {
                find(
                    warn,
                    "runaway-spawn",
                    Some(layer),
                    format!(
                        "its `{key}` may spawn about {at_most:.0} of `{}`, over the {MOST_IN_POOL} a pool holds at `high` (twice \
                         that at `max`): most are dropped, and those kept are the first to fire. Spawn fewer (`count`, `chance`, \
                         `hits`).",
                        ev.name
                    ),
                );
            }
        }
        // Fields that do nothing here.
        if let Some(c) = &sim.collide {
            if c.hit == Hit::Die && c.rest.is_some() {
                find(warn, "ignored-field", Some(layer), "`simulate.collide.rest` is how long it lies once at rest: with `\"hit\": \"die\"` it ends where it strikes and never rests.".into());
            }
            if c.hit == Hit::Bounce && c.bounce >= 0.95 && c.friction <= 0.05 {
                find(note, "endless-bounce", Some(layer), "it bounces back with all its speed and loses none along the ground: it never settles. Lower `bounce` (sparks 0.2..0.45, embers 0.1..0.3) or raise `friction`.".into());
            }
        }
        if e.attached || e.orbit != 0.0 || e.attract > 0.0 {
            find(
                note,
                "ignored-field",
                Some(layer),
                "`attached`, `orbit` and `attract` are the closed form's: a simulated particle is free once born and moves by its `simulate.flow` (a `vortex`, an `attract` flow). Where nothing simulates they still apply.".into(),
            );
        }
        if sim.substeps > 1 && sim.collide.is_none() {
            find(note, "ignored-field", Some(layer), "`simulate.substeps` keeps fast particles from skipping through what they hit: it has no `collide`, so they change nothing but the cost.".into());
        }
        let _ = index;
    }
    // A stand-in with no simulation to stand in for.
    if sims.is_empty() {
        for layer in effect.layers.iter().filter(|l| l.without == Some(Without::Simulation)) {
            find(
                warn,
                "stand-in-for-nothing",
                Some(layer),
                "it is drawn only where nothing simulates (`\"without\": \"simulation\"`), but no layer of this effect is simulated: it \
                 is drawn at `low` and `medium` and missing at `high` and `max`. Remove its `without`, or simulate the layer it stands in for."
                    .into(),
            );
        }
    }
}

#[cfg(test)]
#[path = "sim_tests.rs"]
mod tests;
