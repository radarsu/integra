//! Playing an effect: an [`Instance`] at an age turned into renderer primitives ([`Output`]).
//! Every particle is a function of the instance's seed, its index and the age, never of a frame
//! before: an effect drawn at a moment is the same on every client, in a replay, at any frame
//! rate, and costs nothing while nobody looks at it.

use integra_math::vec::{add, cross, dot, length, normalize_or, normalize_or_zero, scale, sub};
use integra_render::{
    Decal, EffectParticle, EffectSprite, FogBlob, Particle, PointLight, RibbonPoint, Sprite, VFX_ROW, Vfx, VfxDebris,
    VfxEmitter, VfxMaterial, VfxMesh, VfxRibbon, VfxRow, VfxSprite, VfxVolume, emit_hash,
};

use crate::format::{Role, Without};
use crate::inputs::{Formula, Inputs, Values};
use crate::library::*;

/// How finely effects are drawn: the player's graphics setting (its preset's name: `"low"`,
/// `"medium"`, `"high"`, `"max"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Low,
    Medium,
    High,
    Max,
}

impl Quality {
    pub const ALL: [Quality; 4] = [Quality::Low, Quality::Medium, Quality::High, Quality::Max];

    /// Its name, as presets and files write it.
    pub fn name(self) -> &'static str {
        match self {
            Quality::Low => "low",
            Quality::Medium => "medium",
            Quality::High => "high",
            Quality::Max => "max",
        }
    }

    /// The quality named `name`.
    pub fn named(name: &str) -> Result<Quality, String> {
        Quality::ALL
            .into_iter()
            .find(|q| q.name() == name)
            .ok_or_else(|| crate::expand::unknown("quality", name, Quality::ALL.map(Quality::name)))
    }

    /// The share of a layer of `role` drawn at this quality (0: left out; its particles thinned
    /// to the rest standing in for those dropped).
    pub fn keeps(self, role: Role) -> f32 {
        match (role, self) {
            (Role::Gameplay, _) => 1.0,
            (Role::Identity, Quality::Low) => 0.6,
            (Role::Identity, Quality::Medium) => 0.85,
            (Role::Identity, _) => 1.0,
            (Role::Cosmetic, Quality::Low) => 0.0,
            (Role::Cosmetic, Quality::Medium) => 0.5,
            (Role::Cosmetic, _) => 1.0,
        }
    }

    /// Whether `decal` layers play at this quality (where the renderer draws decals at all), their
    /// stand-ins where not: from `Medium` up. Once any decal is drawn every pixel of the ground
    /// and the buildings near the eye looks through the decals' grid, which on the weak GPUs `Low`
    /// is for costs more than the effect itself (an Intel UHD at `Low`: 6.7 ms, `integra vfx bench
    /// --calibrate`, `bench/gpu/vfx/intel-uhd.calibrate.json`).
    pub fn draws_decals(self) -> bool {
        self >= Quality::Medium
    }
}

/// One effect being played.
pub struct Instance<'a> {
    pub effect: EffectId,
    /// Which of its kind it is: picks every particle's own randomness.
    pub seed: u64,
    /// Seconds since it started.
    pub age: f32,
    /// Where its origin is now, and the way it faces (forward; its frame's up is the world's).
    pub origin: [f32; 3],
    pub forward: [f32; 3],
    /// Its origin's velocity, metres a second (what particles inherit, how far it travelled).
    pub velocity: [f32; 3],
    /// Where its origin was `ago` seconds before now (None: it was not yet). By default its
    /// velocity run back from where it is.
    pub path: Option<&'a dyn Fn(f32) -> Option<[f32; 3]>>,
    /// Where it is aimed at (a ribbon's `line` runs to it).
    pub target: Option<[f32; 3]>,
    /// Its size, a multiple of the authored one.
    pub scale: f32,
    /// Its brightness and how much of it there is, a multiple.
    pub intensity: f32,
    /// The share of it drawn beyond what the quality keeps (the significance budget's): its
    /// identity and cosmetic layers are thinned by it, its gameplay ones never.
    pub keep: f32,
    /// Where the renderer draws volumes ([`Output::volumetric`]), how much of its `volume` layers
    /// is drawn against their stand-ins (the layers marked `"without": "volumes"`): 1, the volumes
    /// alone; 0, the stand-ins alone, as where volumes are not drawn; between, both, crossfaded (the
    /// volumes at that opacity, the stand-ins' intensity the rest), so a volume handed over
    /// (`integra_render::VolumeDetail::marched`) gives way to its flipbook over a few frames rather
    /// than at once.
    pub volumes: f32,
    /// Its volumes' claim on the frame's march, 0 first (`integra_render::VfxVolume::rank`):
    /// whoever plays sets it from what matters most to the player.
    pub rank: u32,
    /// The age it was let go at (a shot that struck, a cast that ended): every window closes there
    /// (its emitters stop, its meshes and lights go, its ribbons draw in to where it stopped), what
    /// its emitters spawned lives out its life, and its origin stays where it was then (`origin`
    /// and `velocity` are as they were then). Infinite while it plays.
    pub until: f32,
    /// The ground's height at a place (x, z) in the world: what simulated particles meet
    /// (`crate::sim`). None: nothing to meet.
    pub ground: Option<&'a dyn Fn(f32, f32) -> f32>,
    /// The body it plays on, as it stands this frame (`crate::body`): what an emitter shaped
    /// `{ "body": ... }` spawns on (None: such an emitter spawns nothing).
    pub body: Option<&'a dyn crate::body::Body>,
    /// The wind blowing where it plays, metres a second in the world: the air of an emitter with
    /// a `wind` moves with as much of it, its drag carrying its particles along
    /// (`EmitterFile::wind`).
    pub wind: [f32; 3],
    /// What its player hands over for its file's `inputs` (`crate::inputs`), by name: the rest
    /// play at their defaults.
    pub inputs: Inputs,
}

impl Instance<'_> {
    /// `effect` at `age` at `origin` facing `forward`, still, at its authored size.
    pub fn at(effect: EffectId, seed: u64, age: f32, origin: [f32; 3], forward: [f32; 3]) -> Instance<'static> {
        Instance {
            effect,
            seed,
            age,
            origin,
            forward,
            velocity: [0.0; 3],
            path: None,
            target: None,
            scale: 1.0,
            intensity: 1.0,
            keep: 1.0,
            volumes: 1.0,
            rank: 0,
            until: f32::INFINITY,
            ground: None,
            body: None,
            wind: [0.0; 3],
            inputs: Inputs::NONE,
        }
    }

    pub(crate) fn was(&self, ago: f32) -> Option<[f32; 3]> {
        if ago > self.age + 1e-6 {
            return None;
        }
        match self.path {
            Some(path) => path(ago),
            // Let go: still since then, moving before.
            None => {
                let still = (self.age - self.until).max(0.0);
                Some(sub(self.origin, scale(self.velocity, (ago - still).max(0.0))))
            }
        }
    }
}

/// What effects make in a frame: hand its parts to the renderer's frame.
///
/// A flipbook emitter (one drawing the library's books, not a distortion) is made into a
/// [`VfxEmitter`] record, its curves and path into rows ([`VfxRow`]): with `compact` set the
/// records are handed to the renderer as they are (`emitters`, `rows`), which expands them, on
/// the GPU at `High`; else they are expanded here, into `sprites` (the same sprites: the record's
/// own expansion, `VfxEmitter::expand`).
#[derive(Default)]
pub struct Output {
    /// Hand flipbook emitters over as records rather than as sprites (see above).
    pub compact: bool,
    /// Whether the renderer these are for draws volumes ([`VfxVolume`]: where it does, whoever
    /// plays sets this). With it `volume` layers are played and the layers marked
    /// `"without": "volumes"` (their stand-ins) are not; without it, the other way round.
    pub volumetric: bool,
    /// Whether the renderer these are for draws fog ([`FogBlob`]: it has volumetric light; where it
    /// does, whoever plays sets this). With it `fog` layers are played and the layers marked
    /// `"without": "fog"` (their stand-ins) are not; without it, the other way round.
    pub draws_fog: bool,
    /// Whether the renderer these are for simulates (the compute tier at `High` and `Max`; where
    /// it does, whoever plays sets this). With it a sprite layer with `simulate` keeps its
    /// particles in [`Output::sims`] and steps them (`crate::sim`), and the layers marked
    /// `"without": "simulation"` are not played; without it, those layers play in closed form
    /// (one only events spawn plays nothing) and the stand-ins are played.
    pub simulated: bool,
    /// Whether the renderer these are for draws decals (`integra_render::Vfx::decals`: WebGPU;
    /// where it does, whoever plays sets this). With it `decal` layers are played into
    /// [`Output::decals`] and the layers marked `"without": "decals"` (their stand-ins) are not;
    /// without it, the other way round.
    pub draws_decals: bool,
    /// What a player's "Reduce flashing" leaves of a flash (a share; whoever plays sets it), none
    /// as authored: each `light` layer is held that share as far from its light over a
    /// [`STEADY`] window round it, its flicker and its bursts with it ([`light`]).
    pub reduce_flashing: Option<f32>,
    /// Every playing instance's simulation, kept from frame to frame (not cleared by
    /// [`Output::clear`]; a run not played in a frame is dropped by it).
    pub sims: crate::sim::Sims,
    /// Whether the renderer these are for steps simulations on the GPU (`integra_render::VfxSimFrame`,
    /// the compute tier's VFX; where it does, whoever plays sets this, with [`Output::simulated`]):
    /// a simulation whose layers the GPU can draw (procedural sprites with no trail) is handed
    /// over as records and births ([`Output::vfx`]`.sim`) and stepped and drawn there; the rest
    /// are stepped here.
    pub gpu: bool,
    /// Play this layer alone (its place among the effect's layers), exactly as it is played among
    /// the others: how a tool measures what one layer hands over (`integra vfx explain`).
    pub only: Option<usize>,
    pub particles: Vec<Particle>,
    pub effects: Vec<EffectParticle>,
    pub sprites: Vec<VfxSprite>,
    pub emitters: Vec<VfxEmitter>,
    pub rows: Vec<VfxRow>,
    /// Each emitter's curves' row this frame, by the emitter (its place in the library).
    curve_rows: Vec<(*const Emitter, u32)>,
    pub meshes: Vec<VfxMesh>,
    pub lights: Vec<PointLight>,
    pub materials: Vec<VfxMaterial>,
    pub fog: Vec<FogBlob>,
    /// The volumes made (none unless [`Output::volumetric`]).
    pub volumes: Vec<VfxVolume>,
    /// The debris thrown (`crate::debris`): pieces of the library to draw as the scene's meshes
    /// (`integra_render::VfxPieces::batches`).
    pub debris: Vec<VfxDebris>,
    /// The marks projected on the ground (none unless [`Output::draws_decals`]).
    pub decals: Vec<Decal>,
    /// Their triangles, at the levels drawn.
    pub(crate) debris_triangles: u32,
    points: Vec<RibbonPoint>,
    ribbons: Vec<(std::ops::Range<usize>, u32, [f32; 3])>,
}

impl Output {
    /// A new frame: what the last made is cleared, and a simulation not played in it dropped.
    pub fn clear(&mut self) {
        self.sims.end_frame();
        self.particles.clear();
        self.effects.clear();
        self.sprites.clear();
        self.emitters.clear();
        self.rows.clear();
        self.curve_rows.clear();
        self.meshes.clear();
        self.lights.clear();
        self.materials.clear();
        self.fog.clear();
        self.volumes.clear();
        self.debris.clear();
        self.decals.clear();
        self.debris_triangles = 0;
        self.points.clear();
        self.ribbons.clear();
    }

    /// The ribbons made, over the points they hold.
    pub fn ribbons(&self) -> Vec<VfxRibbon<'_>> {
        self.ribbons
            .iter()
            .map(|(range, material, normal)| VfxRibbon { points: &self.points[range.clone()], material: *material, normal: *normal })
            .collect()
    }

    /// The frame's VFX: these sprites, meshes, materials and fog, and `ribbons` (from
    /// [`Output::ribbons`]).
    pub fn vfx<'a>(&'a self, ribbons: &'a [VfxRibbon<'a>]) -> Vfx<'a> {
        Vfx {
            sprites: &self.sprites,
            ribbons,
            meshes: &self.meshes,
            materials: &self.materials,
            fog: &self.fog,
            emitters: &self.emitters,
            rows: &self.rows,
            volumes: &self.volumes,
            sim: self.sims.frame(),
            decals: &self.decals,
            shattered: &[],
            trails: integra_render::TrailFrame::NONE,
        }
    }

    /// `m`'s index among the frame's materials, added if new (None past the most a frame holds).
    fn material(&mut self, m: VfxMaterial) -> Option<u32> {
        if let Some(i) = self.materials.iter().position(|x| *x == m) {
            return Some(i as u32);
        }
        (self.materials.len() < integra_render::MAX_VFX_MATERIALS).then(|| {
            self.materials.push(m);
            self.materials.len() as u32 - 1
        })
    }
}

/// A number 0..1 from a seed and salts: the same everywhere.
pub(crate) fn hash(seed: u64, a: u64, b: u64) -> f32 {
    let mut x = seed ^ a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

/// The effect's frame: right, up, forward (up the world's, unless it faces straight up or down).
fn frame(forward: [f32; 3]) -> [[f32; 3]; 3] {
    let f = normalize_or(forward, [0.0, 0.0, 1.0]);
    let world_up = if f[1].abs() > 0.98 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] };
    let right = normalize_or_zero(cross(world_up, f));
    let up = cross(f, right);
    [right, up, f]
}

pub(crate) fn in_frame(b: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    add(add(scale(b[0], v[0]), scale(b[1], v[1])), scale(b[2], v[2]))
}

/// A unit vector from two numbers 0..1, even over the sphere.
pub(crate) fn sphere(u: f32, v: f32) -> [f32; 3] {
    let z = 1.0 - 2.0 * u;
    let r = (1.0 - z * z).max(0.0).sqrt();
    let a = v * std::f32::consts::TAU;
    [r * a.cos(), z, r * a.sin()]
}

/// `d` turned up to `spread` radians away from itself, by two numbers 0..1.
pub(crate) fn stray(d: [f32; 3], spread: f32, u: f32, v: f32) -> [f32; 3] {
    if spread <= 0.0 {
        return d;
    }
    let side = integra_math::vec::perpendicular(d);
    let other = cross(d, side);
    let angle = spread * u.sqrt();
    let around = v * std::f32::consts::TAU;
    let off = add(scale(side, around.cos()), scale(other, around.sin()));
    normalize_or(add(scale(d, angle.cos()), scale(off, angle.sin())), d)
}

/// `p` turned `angle` radians about `axis` through `pivot`.
fn turned(p: [f32; 3], pivot: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let v = sub(p, pivot);
    let (s, c) = angle.sin_cos();
    let k = normalize_or(axis, [0.0, 1.0, 0.0]);
    let rotated = add(add(scale(v, c), scale(cross(k, v), s)), scale(k, dot(k, v) * (1.0 - c)));
    add(pivot, rotated)
}

/// A layer as an instance plays it: its size and brightness (the instance's times the layer's
/// own, times what its formulas make of the instance's inputs), where it is from the instance's
/// origin, in the world, its emitter's rate's multiple, and its effect's inputs.
pub(crate) struct Placed<'a> {
    pub(crate) scale: f32,
    pub(crate) intensity: f32,
    pub(crate) offset: [f32; 3],
    /// What its emitter's spawns a second are times (its `rate`'s formula; 1 where it has none).
    pub(crate) rate: f32,
    pub(crate) values: &'a Values,
}

/// `layer` as `instance` plays it, its effect's inputs `values` (see [`Placed`]).
pub(crate) fn placed<'a>(instance: &Instance, layer: &Layer, basis: &[[f32; 3]; 3], values: &'a Values) -> Placed<'a> {
    let by = |f: Option<&Formula>| f.map_or(1.0, |f| f.at(values).max(0.0));
    let driven = layer.driven.as_deref();
    Placed {
        scale: instance.scale * layer.scale * by(driven.and_then(|d| d.scale.as_ref())),
        intensity: instance.intensity * layer.intensity * by(driven.and_then(|d| d.intensity.as_ref())),
        offset: in_frame(basis, scale(layer.offset, instance.scale)),
        rate: match &layer.what {
            What::Sprites(e) => by(e.rate_by.as_ref()),
            _ => 1.0,
        },
        values,
    }
}

/// What pulls `e`'s particles in a wind of `wind` (m/s): its gravity, and the drag carrying them
/// towards the share of the wind its air moves with (`EmitterFile::wind`). Drag towards an air
/// moving at `w` is gravity of `drag * w` more: the closed form, a record and a simulation all
/// carry it exactly so.
pub(crate) fn gravity(e: &Emitter, wind: [f32; 3]) -> [f32; 3] {
    if e.wind > 0.0 && e.drag > 1e-4 { add(e.gravity, scale(wind, e.drag * e.wind)) } else { e.gravity }
}

/// Play `instance` of `library` into `out`, as `quality` draws it.
pub fn play(library: &Library, instance: &Instance, quality: Quality, out: &mut Output) {
    let effect = library.effect(instance.effect);
    if instance.age < 0.0 || instance.age > last_shown(effect, instance.until) {
        return;
    }
    let basis = frame(instance.forward);
    // Its simulated layers stepped to this age (`crate::sim`), where the renderer simulates.
    // Simulations play at `High` and `Max` where the renderer simulates.
    let simulating = out.simulated && quality >= Quality::High;
    // On the GPU where it can be, its layers then drawn there.
    let on_gpu = if simulating && out.gpu && effect.simulates() { crate::sim::gpu_layers(effect) } else { vec![false; effect.layers.len()] };
    if on_gpu.iter().any(|on| *on) {
        crate::sim::hand_over(effect, instance, quality, &basis, &on_gpu, &mut out.sims);
    }
    let mut run = if simulating && effect.simulates() {
        crate::sim::advance(effect, instance, quality, &basis, &on_gpu, &mut out.sims)
    } else {
        None
    };
    let values = Values::of(&effect.inputs, &instance.inputs);
    // How much of its volumes is drawn against their stand-ins: none where volumes are not drawn.
    let volumes = if out.volumetric { instance.volumes.clamp(0.0, 1.0) } else { 0.0 };
    for (index, layer) in effect.layers.iter().enumerate() {
        if !layer.at(quality) || out.only.is_some_and(|only| only != index) {
            continue;
        }
        if layer.without == Some(Without::Simulation) && simulating {
            continue;
        }
        // A volume where the renderer draws volumes (both it and its stand-in while one hands over
        // to the other), fog where it draws fog, a decal where it draws decals and the quality has
        // them; the stand-in of each where not.
        let decals = out.draws_decals && quality.draws_decals();
        match (&layer.what, layer.without) {
            (What::Volume(_), _) if volumes <= 0.0 => continue,
            (What::Fog(_), _) if !out.draws_fog => continue,
            (_, Some(Without::Volumes)) if volumes >= 1.0 => continue,
            (_, Some(Without::Fog)) if out.draws_fog => continue,
            (What::Decal(_), _) if !decals => continue,
            (_, Some(Without::Decals)) if decals => continue,
            _ => {}
        }
        let salt = index as u64 * 0x1_0000;
        let mut placed = placed(instance, layer, &basis, &values);
        // A stand-in fading in as its volume fades out.
        if layer.without == Some(Without::Volumes) {
            placed.intensity *= 1.0 - volumes;
        }
        // Driven to nothing by its inputs: nothing of it is there.
        if layer.driven.is_some() && !(placed.scale > 0.0 && placed.intensity > 0.0) {
            continue;
        }
        if let What::Sprites(e) = &layer.what {
            // Its roles' shares: what of it is there at this quality, thinned to what is drawn.
            let (present, drawn) = layer.role.shares(quality, instance.keep);
            if drawn > 0.0 {
                match (&e.sim, &run) {
                    // Stepped and drawn on the GPU.
                    (Some(_), _) if on_gpu[index] => {}
                    (Some(_), Some(run)) => crate::sim::draw(instance, index, e, &placed, drawn / present, run, out),
                    // Where the renderer does not simulate: in closed form, as if it had no
                    // `simulate` (an emitter only events spawn spawns nothing).
                    _ => emit(instance, effect, layer, e, &basis, &placed, present, drawn / present, salt, out),
                }
            }
            continue;
        }
        if let What::Debris(d) = &layer.what {
            // Thinned piece by piece, as an emitter's particles are.
            let (present, drawn) = layer.role.shares(quality, instance.keep);
            if drawn > 0.0 {
                let window = (layer.start, layer.end.min(effect.duration));
                let placed = (placed.scale, placed.intensity, placed.offset);
                crate::debris::play(
                    library,
                    instance,
                    window,
                    d,
                    &basis,
                    placed,
                    (present, drawn / present),
                    quality,
                    salt,
                    out,
                );
            }
            continue;
        }
        // Drawn whole or not at all: by its highest role.
        let role = layer.role.highest();
        let significance = if role == Role::Gameplay { 1.0 } else { instance.keep.clamp(0.0, 1.0) };
        if quality.keeps(role) * significance <= 0.0 {
            continue;
        }
        match &layer.what {
            What::Sprites(_) => {}
            What::Ribbon(r) => ribbon(instance, effect, layer, r, quality, &basis, &placed, out),
            What::Mesh(m) => mesh(instance, effect, layer, m, &basis, &placed, out),
            What::Light(l) => light(instance, effect, layer, l, &placed, out),
            What::Fog(f) => fog(instance, effect, layer, f, &placed, out),
            What::Volume(v) => volume(instance, effect, layer, v, &basis, &placed, salt, out),
            What::Debris(_) => {}
            What::Decal(d) => decal(instance, effect, layer, d, &basis, &placed, salt, out),
        }
    }
    if let Some(run) = run.take() {
        crate::sim::keep(effect, instance, run, &mut out.sims);
    }
}

/// The age by which an instance of `effect` let go at `until` (infinite: never) shows nothing:
/// each layer's window closed (at its end, the effect's, or `until`), and what it drew then gone
/// (its longest-lived particle; a ribbon drawn in; a held emitter's at once).
fn last_shown(effect: &Effect, until: f32) -> f32 {
    effect
        .layers
        .iter()
        .map(|l| {
            let end = l.end.min(effect.duration).min(until).max(l.start);
            end + match &l.what {
                What::Sprites(e) if e.held && until.is_finite() => 0.0,
                // A simulated particle may lie its `rest` past its life.
                What::Sprites(e) => e.life.most + e.sim.as_ref().and_then(|s| s.collide.as_ref()?.rest).unwrap_or(0.0),
                What::Debris(d) => crate::debris::lasts(d),
                What::Ribbon(r) if until.is_finite() => fading(r),
                What::Ribbon(r) if r.source.spans() => 0.0,
                What::Ribbon(r) => r.length,
                _ => 0.0,
            }
        })
        .fold(0.0, f32::max)
}

/// The layer's own time and where its window's curves are read (0..1), or None outside it: its
/// share of the window, or of the `period` it runs them over again and again (a function of the
/// instance's age alone, as everything is); 0 for a window that never ends and has no period.
fn window(instance: &Instance, effect: &Effect, layer: &Layer, after: f32) -> Option<(f32, f32)> {
    let end = layer.end.min(effect.duration);
    let t = instance.age - layer.start;
    let share = match layer.period {
        Some(period) => (t / period).fract(),
        None if end.is_finite() => t / (end - layer.start),
        None => 0.0,
    };
    (t >= 0.0 && instance.age <= end.min(instance.until + after)).then_some((t, share))
}

/// `material` as a layer `s` times its authored size shows it: a distortion's strength (metres
/// bent for every whole its height rises over a metre) is sized with it, twice (its rise is as
/// much less steep as it is bigger, and what it bends must go as much further), so it bends the
/// light alike across its width at any size. Anything else is as it is.
fn sized(mut material: VfxMaterial, s: f32) -> VfxMaterial {
    if material.flags() & VfxMaterial::DISTORT != 0 {
        material.look[1] *= s * s;
    }
    material
}

/// How one particle moves: where it was born from its emitter's origin, how it set off, and what
/// bends its way since. Its place at any age of its life is a function of these alone, which is
/// what lets a trail be laid along where it has been.
struct Motion<'a> {
    e: &'a Emitter,
    /// The layer's size (speeds and the wander scale by it).
    scale: f32,
    up: [f32; 3],
    life: f32,
    /// Where it was born, from the origin.
    spot: [f32; 3],
    /// The velocity it set off with.
    v0: [f32; 3],
    /// Its wander's phases.
    phases: [f32; 6],
    /// What pulls it: gravity and the wind its drag carries it with ([`gravity`]).
    gravity: [f32; 3],
    /// When it was born (the effect's age): what its curl evolves by.
    born: f32,
}

impl Motion<'_> {
    /// How it moves `a` seconds old, before its emitter's pull, vortex and wander.
    fn velocity(&self, a: f32) -> [f32; 3] {
        let g = self.gravity;
        if self.e.drag > 1e-4 {
            let terminal = scale(g, 1.0 / self.e.drag);
            add(terminal, scale(sub(self.v0, terminal), (-self.e.drag * a).exp()))
        } else {
            add(self.v0, scale(g, a))
        }
    }

    /// Where it is from its emitter's origin `a` seconds old: drag towards where gravity carries
    /// it, in closed form, then the pull back, the vortex and the wander.
    fn place(&self, a: f32) -> [f32; 3] {
        let e = self.e;
        let g = self.gravity;
        let moved = if e.drag > 1e-4 {
            let k = e.drag;
            let decay = (-k * a).exp();
            let terminal = scale(g, 1.0 / k);
            add(scale(terminal, a), scale(sub(self.v0, terminal), (1.0 - decay) / k))
        } else {
            add(scale(self.v0, a), scale(g, 0.5 * a * a))
        };
        let mut p = add(self.spot, moved);
        if e.attract > 0.0 {
            p = scale(p, (-e.attract * a).exp());
        }
        if e.orbit != 0.0 {
            p = turned(p, [0.0; 3], self.up, e.orbit * a);
        }
        let p = add(p, wander(e, self.scale, self.life, &self.phases, a));
        if e.curl[0] > 0.0 {
            let s = self.scale;
            return add(p, integra_render::vfx_curled(self.spot, [e.curl[0] * s, e.curl[1] * s], e.curl[2], self.born, a));
        }
        p
    }

    /// How far it has travelled by `a` seconds old, metres (its speed summed over its life so
    /// far: a function of `a` alone, so a point of its path keeps its distance as it ages).
    fn travelled(&self, a: f32) -> f32 {
        // Gauss-Legendre, four points over 0..a.
        const POINTS: [(f32, f32); 4] =
            [(0.069_431_84, 0.173_927_42), (0.330_009_48, 0.326_072_58), (0.669_990_52, 0.326_072_58), (0.930_568_16, 0.173_927_42)];
        a * POINTS.iter().map(|(x, w)| w * length(self.velocity(x * a))).sum::<f32>()
    }
}

/// How strongly water bends what is behind it when its layer says nothing (`distort`): metres, as seen at
/// its depth, for every whole its height rises over a metre, at the layer's authored size.
pub const WATER_BEND: f32 = 0.04;

#[allow(clippy::too_many_arguments)]
fn emit(
    instance: &Instance,
    effect: &Effect,
    layer: &Layer,
    e: &Emitter,
    basis: &[[f32; 3]; 3],
    placed: &Placed,
    present: f32,
    keep: f32,
    salt: u64,
    out: &mut Output,
) {
    let end = layer.end.min(effect.duration).min(instance.until);
    let age = instance.age;
    if age < layer.start || (e.held && age > instance.until) {
        return;
    }
    let s = placed.scale;
    // The share of it that is there at this quality: the first of its burst, its rate thinner.
    let burst = if present < 1.0 { (e.burst as f32 * present - 1e-3).ceil().max(0.0) as u32 } else { e.burst };
    // Spawn times: the burst at the window's start, then the rate (and the distance travelled,
    // as a rate at the origin's speed) through the window.
    let rate = (e.rate * placed.rate + e.per_metre * length(instance.velocity)) * present.min(1.0);
    let spawning_until = age.min(end);
    let first_alive = (age - e.life.most).max(layer.start);
    // A flipbook emitter is a record (below): its particles are its own expansion's, no list of spawns.
    // Water is drawn sprite by sprite: each with its refraction beside it (below); one spawning on
    // a body is expanded here too (the body is the CPU's, `crate::body`), and one spawning through
    // a box or along the origin's path (shapes a record does not hold).
    let record = matches!((e.look, e.distort), (Look::Book { liquid: false, .. }, None)) && e.body.is_none() && on_record(e.shape) && !e.even;
    let mut spawned: Vec<(u64, f32)> = Vec::new();
    if !record && burst > 0 && layer.start >= first_alive - 1e-6 && layer.start <= age {
        spawned.extend((0..burst as u64).map(|i| (i, layer.start)));
    }
    if !record && rate > 0.0 && spawning_until > layer.start {
        let from = spawned_in(first_alive - layer.start, rate);
        let to = spawned_in(spawning_until - layer.start, rate);
        // A ceiling on the work: no more than a frame could ever show of it.
        let from = from.max(to.saturating_sub(4096));
        for k in from..=to {
            let jitter = hash(instance.seed, salt + 7, k);
            let t = layer.start + (k as f32 + jitter) / rate;
            if t <= age {
                spawned.push((1_000_000 + k, t));
            }
        }
    }
    if record && let Look::Book { book, frames, looped, ramp, .. } = e.look {
        let rates = if rate > 0.0 && spawning_until > layer.start {
            let from = spawned_in(first_alive - layer.start, rate);
            let to = spawned_in(spawning_until - layer.start, rate);
            let from = from.max(to.saturating_sub(4096));
            // None alive when it stopped spawning before the oldest that could still be.
            (from <= to).then(|| (to as u32, (to - from + 1) as u32))
        } else {
            None
        };
        let bursts = if burst > 0 && layer.start >= first_alive - 1e-6 && layer.start <= age { burst } else { 0 };
        let book = Book { book, frames, looped, ramp };
        let record = emitter(instance, layer, e, basis, placed, keep, salt, rate, rates, bursts, book, out);
        if out.compact {
            out.emitters.push(record);
        } else {
            record.expand(&out.rows, &mut out.sprites);
        }
        return;
    }
    // The body it spawns on and the bones named on it, as it stands this frame.
    let body = match (&e.body, instance.body) {
        (Some(shape), Some(body)) => {
            let bones: Vec<u32> = shape.bones.iter().filter_map(|name| body.bone(name)).collect();
            if bones.is_empty() && !shape.bones.is_empty() {
                return;
            }
            Some((body, bones))
        }
        (Some(_), None) => return,
        (None, _) => None,
    };
    let most = if e.most > 0 { e.most as usize } else { usize::MAX };
    let mut drawn = 0;
    for &(i, born) in spawned.iter().rev() {
        if drawn >= most {
            break;
        }
        let h = |k: u64| roll(instance.seed, salt, i, e, burst, k);
        let life = e.life.pick(h(1));
        let a = age - born;
        if a > life {
            continue;
        }
        // Thinned to the share kept, the rest standing in (by a rank even over those alike).
        if keep < 1.0 && h(2) >= keep {
            continue;
        }
        drawn += 1;
        // Where its emitter's origin is for it: where the effect's was when it was born, or (riding
        // with the effect) where the effect's is now.
        let Some(origin) = (if e.attached { Some(instance.origin) } else { instance.was(a) }) else { continue };
        let origin = add(origin, placed.offset);
        // On a body: from its skin as it stands now, moved back by how far the origin has come since
        // it was born where it is left behind.
        let (origin, normal) = match &body {
            Some((body, bones)) => {
                let Some((skin, normal)) = body.surface([h(3), h(4), h(5)], bones) else { continue };
                (add(skin, sub(origin, add(instance.origin, placed.offset))), Some(normal))
            }
            None => (origin, None),
        };
        let (spot, v0) = birth(instance, e, basis, s, &h, normal, a);
        let phases = phases(e, &h);
        let motion = Motion { e, scale: s, up: basis[1], life, spot, v0, phases, gravity: gravity(e, instance.wind), born };
        let p = add(origin, motion.place(a));
        let velocity = motion.velocity(a);
        // Where its origin was when it was `then` seconds old.
        let origin_then = |then: f32| {
            if e.attached { instance.was(a - then).map(|o| add(o, placed.offset)) } else { Some(origin) }
        };
        let path = |then: f32| origin_then(then).map(|o| (add(o, motion.place(then)), motion.travelled(then)));
        draw(e, placed, keep, &h, Seen { p, velocity, a, u: (a / life).clamp(0.0, 1.0), path: &path }, out);
    }
}

/// Where a particle of `e` is born from its emitter's origin and how it sets off (`h` its own
/// randomness, `s` the layer's size): the closed form's, and a simulated particle's. `normal`: the
/// surface it is spawned off by an event (its `normal` direction; the effect's up otherwise).
/// `ago`: seconds since it was born (where a `path` shape lays it: along where the origin was
/// before then).
pub(crate) fn birth(
    instance: &Instance,
    e: &Emitter,
    basis: &[[f32; 3]; 3],
    s: f32,
    h: &dyn Fn(u64) -> f32,
    normal: Option<[f32; 3]>,
    ago: f32,
) -> ([f32; 3], [f32; 3]) {
    let r = e.radius * s;
    let (spot, outward) = match e.shape {
        ShapeKind::Point => ([0.0; 3], sphere(h(3), h(4))),
        ShapeKind::Sphere => {
            let d = sphere(h(3), h(4));
            let reach = if e.surface { r } else { r * h(5).cbrt() };
            (scale(d, reach), d)
        }
        ShapeKind::Disc | ShapeKind::Ring => {
            let angle = h(3) * std::f32::consts::TAU;
            let d = in_frame(basis, [angle.cos(), 0.0, angle.sin()]);
            let reach = if e.surface || e.shape == ShapeKind::Ring { r } else { r * h(5).sqrt() };
            (scale(d, reach), d)
        }
        ShapeKind::Cone => ([0.0; 3], stray(basis[2], e.angle, h(3), h(4))),
        ShapeKind::Line => (scale(basis[2], e.length * s * h(3)), sphere(h(4), h(5))),
        ShapeKind::Box => {
            let half = scale(e.size3, 0.5 * s);
            let mut local = [(h(3) * 2.0 - 1.0) * half[0], (h(4) * 2.0 - 1.0) * half[1], (h(5) * 2.0 - 1.0) * half[2]];
            if e.surface {
                // Onto a face, picked by its area: each pair of faces, then one of the two.
                let areas = [half[1] * half[2], half[0] * half[2], half[0] * half[1]];
                let total = areas.iter().sum::<f32>();
                if total > 0.0 {
                    let pick = h(6) * total;
                    let axis = if pick < areas[0] { 0 } else if pick < areas[0] + areas[1] { 1 } else { 2 };
                    local[axis] = if h(7) < 0.5 { -half[axis] } else { half[axis] };
                }
            }
            let spot = in_frame(basis, local);
            (spot, normalize_or(spot, basis[1]))
        }
        ShapeKind::Path => {
            // Where the origin was some of `length` seconds before it was born (no further back
            // than it was there), from where it was then.
            let born_at = instance.was(ago).unwrap_or(instance.origin);
            let back = (ago + e.length * h(3)).min(instance.age.max(ago));
            let then = instance.was(back).unwrap_or(born_at);
            (sub(then, born_at), sphere(h(4), h(5)))
        }
        // On a body (`emit`): off its skin along its normal there.
        ShapeKind::Body => {
            let n = normal.unwrap_or(basis[1]);
            (scale(n, r), n)
        }
    };
    let direction = match e.direction {
        Direction::Outward => outward,
        Direction::Random => sphere(h(6), h(7)),
        Direction::Frame(d) => normalize_or(in_frame(basis, d), basis[1]),
        Direction::Normal => normal.unwrap_or(basis[1]),
    };
    let direction = stray(direction, e.spread, h(8), h(9));
    let v0 = add(scale(direction, e.speed.pick(h(10)) * s), scale(instance.velocity, e.inherit));
    (spot, v0)
}

/// A particle's wander's phases.
pub(crate) fn phases(e: &Emitter, h: &dyn Fn(u64) -> f32) -> [f32; 6] {
    if e.turbulence[0] > 0.0 { [h(11), h(12), h(13), h(14), h(15), h(16)] } else { [0.0; 6] }
}

/// A particle's wander `a` seconds into a life of `life` (its emitter's `turbulence`, the layer
/// `s` times its size): where it has strayed to from where it would be.
pub(crate) fn wander(e: &Emitter, s: f32, life: f32, h: &[f32; 6], a: f32) -> [f32; 3] {
    use std::f32::consts::TAU;
    if e.turbulence[0] <= 0.0 {
        return [0.0; 3];
    }
    let u = (a / life).clamp(0.0, 1.0);
    let w = e.turbulence[1].max(0.01) * a * TAU;
    let wobble = [
        (w + h[0] * TAU).sin() + 0.5 * (w * 2.3 + h[1] * TAU).sin(),
        (w * 0.9 + h[2] * TAU).sin() + 0.5 * (w * 1.7 + h[3] * TAU).sin(),
        (w * 1.1 + h[4] * TAU).sin() + 0.5 * (w * 2.1 + h[5] * TAU).sin(),
    ];
    scale(wobble, e.turbulence[0] * s * 0.67 * u.sqrt())
}

/// A particle where it is drawn: its place and velocity, `a` seconds into its life,
/// and where it was (with how far it had travelled) when it was younger (`path`: a trail's).
pub(crate) struct Seen<'a> {
    pub p: [f32; 3],
    pub velocity: [f32; 3],
    pub a: f32,
    /// Where its curves are read (0..1): `a / life`, or where a settled particle's rest has them.
    pub u: f32,
    pub path: &'a dyn Fn(f32) -> Option<([f32; 3], f32)>,
}

/// Draw one particle of `e` (its randomness `h`) as `seen`: its size, alpha, colour, glow and
/// erosion over its life, thickened and brightened for those thinned away (`keep`), with its
/// trail. The closed form's particles and simulated ones alike.
pub(crate) fn draw(e: &Emitter, placed: &Placed, keep: f32, h: &dyn Fn(u64) -> f32, seen: Seen, out: &mut Output) {
    let Seen { p, velocity, a, u, path } = seen;
    let s = placed.scale;
    let size = e.size.at(u) * e.size_random.pick(h(17)) * s;
    let alpha = (e.alpha.at(u) * placed.intensity).clamp(0.0, 1.0);
    if size <= 0.0 || alpha <= 0.0 {
        return;
    }
    let color = e.color.at_with(u, &placed.values.colors);
    let spin = e.spin.pick(h(18)) + e.spin_rate.pick(h(19)) * a;
    let glow = e.glow.at(u) * placed.intensity;
    let stretch = scale(velocity, e.stretch);
    let seed = 0.001 + 0.998 * h(20);
    // Standing in for those thinned away: thicker and brighter by as much.
    let thick = |o: f32| if keep < 1.0 { 1.0 - (1.0 - o).powf(1.0 / keep) } else { o };
    let bright = 1.0 / keep;
    if let Some(trail) = &e.trail {
        let tint = scale(trail.color.of(&placed.values.colors), bright);
        trailed(trail, path, s, a, p, size, thick(alpha), tint, out);
    }
    match e.look {
        Look::Trail => {}
        Look::Book { book, frames, looped, ramp, liquid } => {
            let (fps, from, span) = frames_played(e, frames, looped);
            let frame = from + if fps < 0.0 { u * span } else { h(21) * span + a * fps };
            let mut sprite = VfxSprite::new(book, p, size)
                .with_frame(frame)
                .with_tint(color)
                .with_alpha(thick(alpha))
                .with_spin(spin)
                .with_glow(ramp, glow * bright)
                .with_erosion(e.eaten(u))
                .with_seed(seed)
                .with_lit(e.lit);
            if let Some(soft) = e.soft {
                sprite = sprite.with_soft(soft * s);
            }
            if e.flat {
                sprite = sprite.lying([0.0, 1.0, 0.0]);
            } else if e.stretch > 0.0 {
                sprite = sprite.with_axis(stretch);
            }
            // Sized with the layer, as a material's is (`sized`). Water bends what is behind it as well
            // as showing itself: its refraction is a distorting copy of each sprite (its `distort`, if
            // written, how strongly), drawn where the renderer draws distortions. A dense liquid hides
            // what it would bend: as much less of it, and none under an opaque one.
            if liquid {
                let density = e.param.unwrap_or(0.0);
                out.sprites.push(sprite.with_density(density));
                if density < 1.0 {
                    out.sprites.push(sprite.distorting(e.distort.unwrap_or(WATER_BEND) * (1.0 - density) * s * s));
                }
            } else if let Some(strength) = e.distort {
                out.sprites.push(sprite.distorting(strength * s * s));
            } else {
                out.sprites.push(sprite);
            }
        }
        Look::Particle(kind) => {
            let emits = if glow > 0.0 || kind != Sprite::Puff && kind != Sprite::Drop { 1.0 } else { 0.0 };
            let light = if glow > 0.0 { scale(color, glow * bright) } else { color };
            let mut particle =
                Particle::new(p, size, light, thick(alpha), kind).with_spin(spin).with_seed(seed).with_emits(emits);
            if kind == Sprite::Spark || kind == Sprite::Drop {
                particle = particle.with_stretch(stretch);
            }
            if e.flat {
                particle = particle.with_normal([0.0, 1.0, 0.0]);
            }
            if let Some(param) = e.param {
                particle = particle.with_param(param);
            }
            out.particles.push(particle);
        }
        Look::Effect(kind) => {
            let axis = match kind {
                EffectSprite::Flame => scale([0.0, 1.0, 0.0], size * 2.5),
                _ => stretch,
            };
            let mut fx = EffectParticle::new(kind, p, size, color)
                .with_axis(axis)
                .with_alpha(thick(alpha))
                .with_spin(spin)
                .with_emissive(glow * bright)
                .with_seed(seed)
                .with_age(u);
            if e.flat {
                fx.kind |= EffectSprite::FLAT;
            }
            out.effects.push(fx);
        }
    }
}

/// How an emitter `e` plays a book of `frames`: its frames a second (negative: over a particle's life),
/// the first one a particle may start at (over a life: `Texture::opens`), and how many a random start is
/// spread over (over a life: how many it plays). A film (a puff, a burst) held to a slow rate is not played through but drifted
/// in: each particle starts somewhere in its developed middle, never on its first frames, which are
/// one small round body for all of them.
pub(crate) fn frames_played(e: &Emitter, frames: u32, looped: bool) -> (f32, f32, f32) {
    let n = frames as f32;
    match e.frames {
        Frames::Life(_) if looped => (-1.0, 0.0, n),
        Frames::Life(opens) => (-1.0, opens * n, (1.0 - opens) * n - 1.0),
        Frames::Rate(fps) if looped => (fps, 0.0, n),
        Frames::Rate(fps) => {
            let played = fps * e.life.most;
            if played > 0.5 * n { (fps, 0.0, 0.0) } else { (fps, 0.3 * n, (0.8 * n - 0.3 * n - played).max(0.0)) }
        }
    }
}

/// A particle's trail: a ribbon from where it is (`head`, `a` seconds old, `size` its radius)
/// back along where it has been over the trail's length, never before its birth (`path`: where
/// it was at an age, and how far it had travelled; None where that is not known). Its width and
/// alpha run from its head to the end of what there is of it; u is how far the particle had
/// travelled at each point, so its material stays where it was laid (drawn out with the layer's
/// size `s`).
#[allow(clippy::too_many_arguments)]
fn trailed(
    trail: &Trail,
    path: &dyn Fn(f32) -> Option<([f32; 3], f32)>,
    s: f32,
    a: f32,
    head: [f32; 3],
    size: f32,
    alpha: f32,
    tint: [f32; 3],
    out: &mut Output,
) {
    let span = trail.length.min(a);
    if span <= 1e-4 {
        return;
    }
    let Some(material) = out.material(trail.material) else { return };
    let start = out.points.len();
    let n = trail.segments;
    for k in 0..=n {
        let along = k as f32 / n as f32;
        let then = a - span * along;
        let Some((position, travelled)) = path(then) else { break };
        out.points.push(RibbonPoint {
            position: if k == 0 { head } else { position },
            width: trail.width.at(along) * size * 2.0,
            color: [tint[0], tint[1], tint[2], (trail.alpha.at(along) * alpha).clamp(0.0, 1.0)],
            // Its material drawn out with the layer's size, as its width is.
            u: travelled * trail.u_scale / s,
        });
    }
    let end = out.points.len();
    if end - start >= 2 {
        out.ribbons.push((start..end, material, [0.0; 3]));
    } else {
        out.points.truncate(start);
    }
}

/// Whether an emitter spawning through `shape` may be a record (`integra_render::VfxEmitter`, which
/// holds a point, a sphere, a disc, a ring, a cone or a line): one through a box, along the
/// origin's path or on a body is expanded here.
fn on_record(shape: ShapeKind) -> bool {
    !matches!(shape, ShapeKind::Box | ShapeKind::Path | ShapeKind::Body)
}

/// A flipbook look's book, its frames, whether they loop, and its ramp.
struct Book {
    book: u32,
    frames: u32,
    looped: bool,
    ramp: u32,
}

/// How many `rate` a second has spawned in `seconds`: past what is counted (a formula divided by
/// next to nothing) no more, all of them just born.
pub(crate) fn spawned_in(seconds: f32, rate: f32) -> u64 {
    (seconds * rate).floor().clamp(0.0, 4e9) as u64
}

/// A number from a seed and a salt, 32 bits of it: an emitter record's own randomness.
pub(crate) fn seed32(seed: u64, salt: u64) -> u32 {
    let mut x = seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA076_1D64_78BD_642F;
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 32) as u32
}

/// The record of a flipbook emitter `e` of `layer` as `instance` plays it: `rate` its spawns a
/// second, `rates` its rate's newest spawn and how many may be alive, `bursts` its burst's (see
/// `integra_render::VfxEmitter`). Its curves' row is shared by every instance of it this frame; a
/// path is a row of its own.
#[allow(clippy::too_many_arguments)]
fn emitter(
    instance: &Instance,
    layer: &Layer,
    e: &Emitter,
    basis: &[[f32; 3]; 3],
    placed: &Placed,
    keep: f32,
    salt: u64,
    rate: f32,
    rates: Option<(u32, u32)>,
    bursts: u32,
    look: Book,
    out: &mut Output,
) -> VfxEmitter {
    let s = placed.scale;
    let key = e as *const Emitter;
    let curves = match out.curve_rows.iter().find(|(k, _)| *k == key) {
        Some(&(_, row)) => row,
        None => {
            let row = std::array::from_fn(|i| {
                let u = i as f32 / (VFX_ROW - 1) as f32;
                [e.size.at(u), e.alpha.at(u), e.glow.at(u), e.eaten(u)]
            });
            out.rows.push(row);
            let at = out.rows.len() as u32 - 1;
            out.curve_rows.push((key, at));
            at
        }
    };
    let offset = placed.offset;
    let (path, path_span) = match instance.path {
        Some(_) if !e.attached => {
            let span = instance.age.min(e.life.most).max(1e-3);
            let row = std::array::from_fn(|i| {
                let ago = span * i as f32 / (VFX_ROW - 1) as f32;
                match instance.was(ago) {
                    Some(p) => {
                        let p = add(p, offset);
                        [p[0], p[1], p[2], 1.0]
                    }
                    None => [0.0; 4],
                }
            });
            out.rows.push(row);
            (out.rows.len() as u32 - 1, span)
        }
        _ => (VfxEmitter::NO_PATH, 0.0),
    };
    let shape = match e.shape {
        ShapeKind::Point => VfxEmitter::POINT,
        ShapeKind::Sphere => VfxEmitter::SPHERE,
        ShapeKind::Disc => VfxEmitter::DISC,
        ShapeKind::Ring => VfxEmitter::RING,
        ShapeKind::Cone => VfxEmitter::CONE,
        ShapeKind::Line => VfxEmitter::LINE,
        // Never a record (`emit`, `on_record`).
        ShapeKind::Body | ShapeKind::Box | ShapeKind::Path => VfxEmitter::POINT,
    };
    let (kind, direction) = match e.direction {
        Direction::Outward => (VfxEmitter::OUTWARD, [0.0; 3]),
        Direction::Random => (VfxEmitter::RANDOM, [0.0; 3]),
        Direction::Frame(d) => (VfxEmitter::FRAME, normalize_or(in_frame(basis, d), basis[1])),
        // Off a surface only where an event spawns it (simulated): up otherwise.
        Direction::Normal => (VfxEmitter::FRAME, basis[1]),
    };
    let switches = [(e.surface, VfxEmitter::SURFACE), (e.attached, VfxEmitter::ATTACHED), (e.flat, VfxEmitter::FLAT)];
    let flags = switches.iter().filter(|(on, _)| *on).fold(shape | kind, |f, (_, bit)| f | bit);
    let (fps, frame_from, frame_span) = frames_played(e, look.frames, look.looped);
    let (newest, rates) = rates.unwrap_or((0, 0));
    // Its smoke's albedo at its birth and its death (a flipbook's colour is no more: the library).
    let colors = &placed.values.colors;
    let (color, color_end) = e.color.linear(colors).unwrap_or_else(|| (e.color.at_with(0.0, colors), e.color.at_with(1.0, colors)));
    let mut record = VfxEmitter {
        origin: add(instance.origin, offset),
        age: instance.age,
        velocity: instance.velocity,
        still: (instance.age - instance.until).max(0.0),
        right: basis[0],
        scale: s,
        up: basis[1],
        intensity: placed.intensity,
        forward: basis[2],
        keep,
        start: layer.start,
        rate,
        newest,
        rates,
        bursts,
        drawn: u32::MAX,
        seed: seed32(instance.seed, salt),
        flags,
        life: [e.life.least, e.life.most],
        speed: [e.speed.least, e.speed.most],
        radius: e.radius * s,
        angle: e.angle,
        length: e.length * s,
        spread: e.spread,
        direction,
        inherit: e.inherit,
        gravity: gravity(e, instance.wind),
        drag: e.drag,
        attract: e.attract,
        orbit: e.orbit,
        turbulence: e.turbulence,
        size_random: [e.size_random.least, e.size_random.most],
        spin: [e.spin.least, e.spin.most],
        spin_rate: [e.spin_rate.least, e.spin_rate.most],
        stretch: e.stretch,
        lit: e.lit,
        color,
        soft: e.soft.map_or(-1.0, |soft| soft * s),
        color_end,
        book: look.book,
        ramp: look.ramp as f32,
        fps,
        frame_span,
        frame_from,
        curves,
        path,
        path_span,
        curl: [e.curl[0] * s, e.curl[1] * s],
        curl_evolve: e.curl[2],
        pad: [0; 2],
    };
    // At most `most` drawn, the newest: the cut past the candidate drawing the last of them.
    if e.most > 0 {
        let mut drawn = 0;
        for j in 0..record.candidates() {
            let (id, born) = if j < record.rates {
                let k = record.newest - j;
                (1_000_000 + k, record.start + (k as f32 + emit_hash(record.seed, 7, k)) / record.rate)
            } else {
                (record.bursts - 1 - (j - record.rates), record.start)
            };
            let life = e.life.pick(emit_hash(record.seed, 1, id));
            if born > record.age || record.age - born > life || (keep < 1.0 && emit_hash(record.seed, 2, id) >= keep) {
                continue;
            }
            drawn += 1;
            if drawn == e.most {
                record.drawn = j + 1;
                break;
            }
        }
    }
    record
}

/// How long a ribbon takes to fade out once its effect is let go.
fn fading(r: &Ribbon) -> f32 {
    if r.source.spans() { 0.1 } else { r.length.clamp(0.02, 0.2) }
}

#[allow(clippy::too_many_arguments)]
fn ribbon(
    instance: &Instance,
    effect: &Effect,
    layer: &Layer,
    r: &Ribbon,
    quality: Quality,
    basis: &[[f32; 3]; 3],
    placed: &Placed,
    out: &mut Output,
) {
    let Some((_, share)) = window(instance, effect, layer, fading(r)) else { return };
    let s = placed.scale;
    let Some(material) = out.material(sized(r.material, s)) else { return };
    // Its material drawn out with its size, as its width is: its pattern keeps its shape.
    let u_scale = r.u_scale / s;
    // Let go: still since then, and fading out.
    let still = (instance.age - instance.until).max(0.0);
    let fade = r.fade.at(share) * placed.intensity * (1.0 - still / fading(r)).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return;
    }
    let offset = placed.offset;
    let normal = if r.flat { [0.0, 1.0, 0.0] } else { [0.0; 3] };
    let color = r.color.of(&placed.values.colors);
    // From the origin to somewhere: its `to`, the instance's target, or its length along forward.
    let from = add(instance.origin, offset);
    let to = match r.to {
        Some(to) => add(instance.origin, in_frame(basis, scale(to, instance.scale))),
        None => instance.target.unwrap_or(add(instance.origin, scale(basis[2], r.length * s))),
    };
    if r.source == RibbonSource::Arc {
        let core = r.channel.and_then(|channel| out.material(channel));
        arc(instance, layer, r, quality, (from, to), s, fade, (material, core, color), out);
        return;
    }
    let speed = length(instance.velocity);
    let start = out.points.len();
    let n = r.segments as usize;
    for k in 0..=n {
        let along = k as f32 / n as f32;
        let (position, u) = match r.source {
            RibbonSource::Line => {
                (integra_math::vec::lerp(from, to, along), along * integra_math::vec::distance(from, to) * u_scale)
            }
            _ => {
                let ago = along * r.length;
                let Some(p) = instance.was(ago) else { break };
                // u fixed to the world: how far the origin had gone when it was there.
                let travelled = (instance.age - ago).min(instance.until) * speed;
                let mut p = add(p, offset);
                let behind = (ago - still).max(0.0) * speed;
                let wavelength = r.wavelength * s;
                match r.source {
                    RibbonSource::Wave => {
                        let phase = (behind / wavelength - instance.age * r.speed + r.phase) * std::f32::consts::TAU;
                        // Held straight at the head, swaying fully a quarter of the way back.
                        let sway = r.amplitude * s * phase.sin() * (along * 4.0).min(1.0);
                        p = add(p, scale(basis[0], sway));
                        p = add(p, scale(basis[1], r.rise * s * (phase * 0.5).cos() * along.sqrt()));
                    }
                    RibbonSource::Helix => {
                        let phase = (behind / wavelength + instance.age * r.speed + r.phase) * std::f32::consts::TAU;
                        let coil = add(scale(basis[0], phase.cos()), scale(basis[1], phase.sin()));
                        p = add(p, scale(coil, r.amplitude * s));
                    }
                    _ => {}
                }
                (p, travelled * u_scale)
            }
        };
        let alpha = r.alpha.at(along) * fade;
        out.points.push(RibbonPoint {
            position,
            width: r.width.at(along) * s,
            color: [color[0], color[1], color[2], alpha.clamp(0.0, 1.0)],
            u,
        });
    }
    let end = out.points.len();
    if end - start >= 2 {
        out.ribbons.push((start..end, material, normal));
    } else {
        out.points.truncate(start);
    }
}

/// How a bolt struck `speed` times a second goes, `clock` seconds after its layer began: which
/// stroke it is on, and how bright that has it (0..1). Each stroke flares and dies away before the next,
/// the first the brightest; after the last of `strikes` (0: they never end) nothing strikes again and
/// what is left is the channel's afterimage. Not struck (`speed` 0): steady.
fn stroke(seed: u64, clock: f32, speed: f32, strikes: u32) -> (u64, f32) {
    if speed <= 0.0 {
        return (0, 1.0);
    }
    let x = (clock * speed).max(0.0);
    let last = if strikes > 0 { strikes as f32 - 1.0 } else { f32::INFINITY };
    let roll = x.floor().min(last);
    let strength = if roll < 1.0 { 1.0 } else { 0.5 + 0.5 * hash(seed, 71, roll as u64) };
    (roll as u64, strength * (AFTERIMAGE + (1.0 - AFTERIMAGE) * (-DIES * (x - roll)).exp()))
}

/// How bright a bolt struck `speed` times a second is on the average of a stroke, to when it strikes.
pub(crate) fn flaring(speed: f32) -> f32 {
    if speed <= 0.0 { 1.0 } else { AFTERIMAGE + (1.0 - AFTERIMAGE) * (1.0 - (-DIES).exp()) / DIES }
}

/// What a stroke leaves of its light once it has died away: the channel still faintly aglow.
const AFTERIMAGE: f32 = 0.08;
/// How fast a stroke's light dies away: by this many times e until the next would strike.
const DIES: f32 = 3.2;

/// The randomness of a bolt's shape: what stays from stroke to stroke (`kept`: a return stroke runs
/// down the channel the first one opened) and what each stroke changes of it (`rolled`).
#[derive(Clone, Copy)]
struct Grain {
    kept: u64,
    rolled: u64,
}

/// `from` to `to` as current runs, laid onto the end of `points`: broken at its middle and pushed
/// aside, then each half likewise, and so on, so its kinks come at every size and at uneven
/// distances and both its ends are exactly where they are said to be. It strays about
/// `amplitude` metres over stretches longer than a few kinks of `wavelength`, as much less over
/// shorter ones. `level`: sideways only, hardly up or down (along the ground). `salt`: which channel
/// of the bolt. Returns how many pieces it is in.
fn channel(
    points: &mut Vec<RibbonPoint>,
    (from, to): ([f32; 3], [f32; 3]),
    (amplitude, wavelength): (f32, f32),
    level: bool,
    most: u32,
    grain: Grain,
    salt: u64,
) -> usize {
    let span = integra_math::vec::distance(from, to);
    let levels = ((4.0 * span / wavelength).max(1.0).log2().ceil() as u32).clamp(2, most);
    let n = 1usize << levels;
    let start = points.len();
    let blank = RibbonPoint { position: from, width: 0.0, color: [0.0; 4], u: 0.0 };
    points.resize(start + n + 1, blank);
    points[start + n].position = to;
    for l in 0..levels {
        let step = n >> l;
        for i in (step / 2..n).step_by(step) {
            let (a, b) = (points[start + i - step / 2].position, points[start + i + step / 2].position);
            let way = sub(b, a);
            let long = length(way);
            let side = if level { normalize_or(cross([0.0, 1.0, 0.0], way), [1.0, 0.0, 0.0]) } else { integra_math::vec::perpendicular(normalize_or(way, [0.0, 1.0, 0.0])) };
            let other = normalize_or(cross(way, side), [0.0, 1.0, 0.0]);
            // Its broad run is the channel's own, its fine kinks each stroke's.
            let broad = (long / wavelength - 0.8).clamp(0.0, 1.0);
            let roll = |k: u64| {
                let at = |seed: u64| hash(seed, salt * 4 + k, i as u64) * 2.0 - 1.0;
                at(grain.kept) * broad * 0.9 + at(grain.rolled) * (1.0 - 0.75 * broad)
            };
            let reach = (amplitude * (long / (3.0 * wavelength)).min(1.0)).min(0.3 * long);
            let up = if level { 0.12 } else { 1.0 };
            let middle = integra_math::vec::lerp(a, b, 0.5 + 0.17 * roll(0));
            points[start + i].position = add(middle, add(scale(side, roll(1) * reach), scale(other, roll(2) * reach * up)));
        }
    }
    n
}

/// Lightning, or any current: from `from` to exactly `to`, a hair-thin white-hot channel
/// ([`channel`]) in the light round it, `branches` forks leaving it, most of them short, some
/// forking again, each thinning to nothing. Nothing is filled in between: the light is a strip of
/// its own that falls off from the channel's line. Struck `speed` times a second ([`stroke`]), each
/// stroke down the same channel but for its fine kinks. Its shape is rolled from the instance's
/// seed and the ribbon's `phase` alone. `glow` and `core`: the materials its light and its channel
/// are drawn with. `quality`: how fine its kinks go and how much of it forks (the channel itself is
/// always there, from end to end).
#[allow(clippy::too_many_arguments)]
fn arc(
    instance: &Instance,
    layer: &Layer,
    r: &Ribbon,
    quality: Quality,
    (from, to): ([f32; 3], [f32; 3]),
    s: f32,
    fade: f32,
    (glow, core, color): (u32, Option<u32>, [f32; 3]),
    out: &mut Output,
) {
    let span = integra_math::vec::distance(from, to);
    if span <= 1e-4 {
        return;
    }
    let (roll, flare) = stroke(instance.seed, instance.age - layer.start, r.speed, r.strikes);
    let kept = instance.seed ^ ((r.phase.to_bits() as u64) << 20);
    let grain = Grain { kept, rolled: kept ^ (roll + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93) };
    let kink = (r.amplitude * s, r.wavelength * s);
    let bright = fade * flare;
    // White-hot while it is struck, its glow's own colour as it cools.
    let heat = (flare * 1.4).min(1.0) * 0.88;
    let hot = integra_math::vec::lerp(color, [1.0; 3], heat);
    let paint = |c: [f32; 3], a: f32| [c[0], c[1], c[2], a.clamp(0.0, 1.0)];
    // A strip's points `n` pieces from `start` on, dressed as the channel `thick` metres wide.
    let dress = |points: &mut [RibbonPoint], salt: u64, wide: &dyn Fn(f32) -> f32, there: &dyn Fn(f32) -> f32| {
        let n = points.len() - 1;
        for (k, p) in points.iter_mut().enumerate() {
            let t = k as f32 / n as f32;
            // No part of it as thick or as bright as the next.
            let own = hash(grain.rolled, 60 + salt, k as u64);
            p.width = wide(t) * (0.65 + 0.7 * own);
            p.color = paint(hot, there(t) * (0.75 + 0.25 * own));
        }
    };
    // The light round a channel at `points`: along its run with the kinks smoothed out, so its strip
    // never folds over itself.
    let lit = |points: &mut Vec<RibbonPoint>, start: usize, n: usize, every: usize, wide: &dyn Fn(f32) -> f32, there: &dyn Fn(f32) -> f32| {
        let first = points.len();
        for j in 0..=n / every {
            let i = j * every;
            let t = i as f32 / n as f32;
            let reach = if i == 0 || i == n { 0 } else { (every / 2 + 1).min(i).min(n - i) };
            let (mut sum, mut weight) = ([0.0; 3], 0.0);
            for k in i - reach..=i + reach {
                let w = 1.0 + reach as f32 - k.abs_diff(i) as f32;
                (sum, weight) = (add(sum, scale(points[start + k].position, w)), weight + w);
            }
            points.push(RibbonPoint { position: scale(sum, 1.0 / weight), width: wide(t), color: paint(color, there(t)), u: t });
        }
        first..points.len()
    };
    // The levels its channel and its forks are broken to, how many forks, and whether they fork again.
    let (fine, fine_forks, forks, again) = match quality {
        Quality::Low => (4, 2, 1, false),
        Quality::Medium => (5, 3, 2, false),
        Quality::High | Quality::Max => (6, 4, u32::MAX, true),
    };
    let start = out.points.len();
    let n = channel(&mut out.points, (from, to), kink, r.flat, fine, grain, 0);
    if let Some([intensity, radius]) = r.light {
        // Struck as it is (with "Reduce flashing", held that share as far from its average, as any
        // light's bursts are), from a little short of where it strikes: what it strikes is lit from
        // above, not from within.
        let struck = match out.reduce_flashing {
            None => flare,
            Some(left) => {
                let clock = instance.age - layer.start;
                let lit = |k: usize| match clock + STEADY * (k as f32 / (STEADY_SAMPLES - 1) as f32 - 0.5) {
                    before if before < 0.0 => 0.0,
                    t => stroke(instance.seed, t, r.speed, r.strikes).1,
                };
                let average = (0..STEADY_SAMPLES).map(lit).sum::<f32>() / STEADY_SAMPLES as f32;
                average + (flare - average) * left
            }
        };
        let intensity = intensity * struck * fade;
        if intensity > 0.0 {
            let position = integra_math::vec::lerp(to, from, 0.1);
            out.lights.push(PointLight { position, radius: radius * s, color, intensity });
        }
    }
    let there = |t: f32| r.alpha.at(t) * bright;
    let ends = |range: std::ops::Range<usize>, material: u32| (range, material, [0.0; 3]);
    let strip = lit(&mut out.points, start, n, (n / 16).max(2), &|t| r.width.at(t) * s, &there);
    out.ribbons.push(ends(strip, glow));
    let Some(core) = core else { return };
    let thick = r.core * s;
    dress(&mut out.points[start..=start + n], 0, &|t| r.width.at(t) * thick, &there);
    out.ribbons.push(ends(start..start + n + 1, core));
    // Forks: what the first stroke tries on its way down, dim once the channel is open.
    let line = scale(sub(to, from), 1.0 / span);
    let tried = if r.strikes > 0 && roll > 0 { 0.35 } else { 0.8 };
    for b in 0..r.branches.min(forks) as u64 {
        let h = |k: u64| hash(kept, 80 + k, b);
        let at = (((0.06 + 0.76 * h(0)) * n as f32) as usize).clamp(1, n - 1);
        let leaves = at as f32 / n as f32;
        // Most of them short, few long.
        let reach = span * (0.05 + 0.42 * h(3) * h(3)) * (1.0 - 0.6 * leaves);
        let (mut root, mut heading, mut reach) = (start + at, line, reach);
        let (wide, dim) = (r.width.at(leaves), r.alpha.at(leaves) * bright * tried);
        for again in 0..1 + (again && reach > 2.0 * kink.1) as u64 {
            let g = |k: u64| hash(kept, 90 + k + 10 * again, b);
            let side = if r.flat { normalize_or(cross([0.0, 1.0, 0.0], heading), [1.0, 0.0, 0.0]) } else { integra_math::vec::perpendicular(heading) };
            let around = if r.flat { if g(1) < 0.5 { 0.0 } else { std::f32::consts::PI } } else { g(1) * std::f32::consts::TAU };
            let off = add(scale(side, around.cos()), scale(cross(heading, side), around.sin()));
            let angle = (16.0 + 34.0 * g(2)).to_radians();
            heading = normalize_or(add(scale(heading, angle.cos()), scale(off, angle.sin())), line);
            let from = out.points[root].position;
            let end = add(from, scale(heading, reach));
            let first = out.points.len();
            let m = channel(&mut out.points, (from, end), (kink.0 * 0.6, kink.1 * 0.8), r.flat, fine_forks, grain, 10 + b * 2 + again);
            let small = 0.6 / (1.0 + again as f32);
            let strip = lit(&mut out.points, first, m, (m / 4).max(1), &|t| wide * s * small * (1.0 - 0.8 * t), &|t| dim * small * (1.0 - t));
            out.ribbons.push(ends(strip, glow));
            dress(&mut out.points[first..=first + m], 1 + b * 2 + again, &|t| wide * thick * small * (1.0 - 0.85 * t), &|t| dim * (1.0 - t).sqrt());
            out.ribbons.push(ends(first..first + m + 1, core));
            // It forks again from its middle, half as far.
            (root, reach) = (first + m / 2, reach * 0.45);
        }
    }
}

/// A layer's own axes in the effect's frame, turned by `rotation` (radians about x, y, z: y, then
/// x, then z) and `about_y` more about y.
fn turned_axes(mut axes: [[f32; 3]; 3], rotation: [f32; 3], about_y: f32) -> [[f32; 3]; 3] {
    let [rx, ry, rz] = rotation;
    for (axis, angle) in [([0.0, 0.0, 1.0], rz), ([1.0, 0.0, 0.0], rx), ([0.0, 1.0, 0.0], ry + about_y)] {
        if angle != 0.0 {
            for a in &mut axes {
                *a = turned(*a, [0.0; 3], axis, angle);
            }
        }
    }
    axes
}

/// The frame a layer that may stand `upright` in the world is placed in.
fn standing(basis: &[[f32; 3]; 3], upright: bool) -> [[f32; 3]; 3] {
    if upright {
        let f = normalize_or([basis[2][0], 0.0, basis[2][2]], [0.0, 0.0, 1.0]);
        [cross([0.0, 1.0, 0.0], f), [0.0, 1.0, 0.0], f]
    } else {
        *basis
    }
}

fn mesh(instance: &Instance, effect: &Effect, layer: &Layer, m: &MeshLayer, basis: &[[f32; 3]; 3], placed: &Placed, out: &mut Output) {
    let Some((t, share)) = window(instance, effect, layer, 0.0) else { return };
    let alpha = m.alpha.at(share) * placed.intensity;
    if alpha <= 0.0 {
        return;
    }
    let Some(material) = out.material(sized(m.material, placed.scale)) else { return };
    let color = m.color.of(&placed.values.colors);
    let s = placed.scale * m.scale.at(share);
    let frame = standing(basis, m.upright);
    // Turned in its frame (y, then x, then z), then about its own y as it spins.
    let axes = turned_axes([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], m.rotation, m.spin * t);
    let world = |v: [f32; 3]| in_frame(&frame, v);
    let x = scale(world(axes[0]), m.dimensions[0] * s);
    let y = scale(world(axes[1]), m.dimensions[1] * s);
    let z = scale(world(axes[2]), m.dimensions[2] * s);
    let at = add(instance.origin, placed.offset);
    let transform = [[x[0], x[1], x[2], 0.0], [y[0], y[1], y[2], 0.0], [z[0], z[1], z[2], 0.0], [at[0], at[1], at[2], 1.0]];
    let mut params = m.params;
    if m.shape == integra_render::VfxShape::Band || m.shape == integra_render::VfxShape::Crescent {
        params[0] = params[0].clamp(0.0, 1.0);
    }
    out.meshes.push(
        VfxMesh::new(m.shape, transform, material)
            .with_color([color[0], color[1], color[2], alpha.min(1.0)])
            .with_params(params)
            .with_reveal(m.reveal[0].at(share), m.reveal[1].at(share))
            .with_time(hash(instance.seed, 31, 0) * 10.0),
    );
}

/// Seconds of a light's life its "Reduce flashing" light is the average of ([`Output::reduce_flashing`]):
/// a third of a second, so what flashes more than three times a second (the most a flashing
/// light should) is held near its average, and a light lit steadily is as it was.
pub const STEADY: f32 = 1.0 / 3.0;

/// The samples of a light's [`STEADY`] window averaged.
const STEADY_SAMPLES: usize = 9;

/// A light layer's light at its place over its window, its flicker in (and with "Reduce flashing",
/// held that share as far from its average over [`STEADY`] seconds round it: its bursts and
/// flicker softened, its steady light as it was), scaled by the instance.
fn light(instance: &Instance, effect: &Effect, layer: &Layer, l: &LightLayer, placed: &Placed, out: &mut Output) {
    let Some((t, share)) = window(instance, effect, layer, 0.0) else { return };
    let seed = hash(instance.seed, 41, 0);
    let mut lit = light_at(l, seed, t, share);
    if let Some(left) = out.reduce_flashing {
        // The share of its window a second is: none for one that holds its light forever.
        let end = layer.end.min(effect.duration);
        let rate = match layer.period {
            Some(period) => 1.0 / period,
            None if end.is_finite() => 1.0 / (end - layer.start),
            None => 0.0,
        };
        let average = (0..STEADY_SAMPLES)
            .map(|k| {
                let at = t + STEADY * (k as f32 / (STEADY_SAMPLES - 1) as f32 - 0.5);
                let into = at * rate;
                match layer.period {
                    // Before it is lit, and past its end, it is dark.
                    _ if at < 0.0 => 0.0,
                    None if into > 1.0 => 0.0,
                    None => light_at(l, seed, at, into),
                    Some(_) => light_at(l, seed, at, into.fract()),
                }
            })
            .sum::<f32>()
            / STEADY_SAMPLES as f32;
        lit = average + (lit - average) * left;
    }
    let intensity = lit * placed.intensity;
    if intensity <= 0.0 {
        return;
    }
    out.lights.push(PointLight {
        position: add(instance.origin, placed.offset),
        radius: l.radius.at(share) * placed.scale,
        color: l.color.of(&placed.values.colors),
        intensity,
    });
}

/// A light layer's light `t` seconds into its window, `share` of the way through it: its curve,
/// flickering by its `flicker` (`seed`: its instance's own).
fn light_at(l: &LightLayer, seed: f32, t: f32, share: f32) -> f32 {
    let flicker = if l.flicker > 0.0 {
        let w = t * 13.0 + seed * 10.0;
        1.0 - l.flicker * (0.5 + 0.3 * w.sin() + 0.2 * (w * 2.7).sin()).clamp(0.0, 1.0)
    } else {
        1.0
    };
    l.intensity.at(share) * flicker
}

/// How long `effect` shows, its last particle's death included (an instance older than this
/// draws nothing and may be let go): infinite for one played as long as it is kept.
pub fn lasts(library: &Library, effect: EffectId) -> f32 {
    last_shown(library.effect(effect), f32::INFINITY)
}

/// A layer's fog over its window: at its place in the effect's frame, its radius, density and glow
/// by their curves over the window, scaled by the instance (its size; its intensity thickens it).
fn fog(instance: &Instance, effect: &Effect, layer: &Layer, f: &FogLayer, placed: &Placed, out: &mut Output) {
    let Some((_, share)) = window(instance, effect, layer, 0.0) else { return };
    let radius = f.radius.at(share) * placed.scale;
    let density = f.density.at(share) * placed.intensity;
    let glow = f.glow.at(share) * placed.intensity;
    if radius <= 0.0 || (density <= 0.0 && glow <= 0.0) {
        return;
    }
    out.fog.push(
        FogBlob::new(add(instance.origin, placed.offset), radius, density.max(0.0))
            .with_albedo(f.albedo)
            .with_emission(scale(f.emission, glow.max(0.0)))
            .with_noise(f.noise),
    );
}

/// A layer's volume over its window: its box placed in the effect's frame (a cone's laid along
/// forward from its apex at the layer's place), sized by its curve and the instance, its density,
/// glow, heat, erosion and hollow by their curves; the layer's and the instance's intensity
/// thicken its smoke and brighten its fire; the instance's claim on the march its rank, and how
/// much of its volumes is drawn against their stand-ins its opacity ([`Instance::volumes`]).
#[allow(clippy::too_many_arguments)]
fn volume(
    instance: &Instance,
    effect: &Effect,
    layer: &Layer,
    v: &VolumeLayer,
    basis: &[[f32; 3]; 3],
    placed: &Placed,
    salt: u64,
    out: &mut Output,
) {
    let Some((_, share)) = window(instance, effect, layer, 0.0) else { return };
    let density = v.density.at(share).max(0.0) * placed.intensity;
    let glow = v.glow.at(share).max(0.0) * placed.intensity;
    let erosion = v.erosion.at(share).clamp(0.0, 1.0);
    let s = placed.scale * v.scale.at(share);
    if s <= 0.0 || erosion >= 1.0 || (density <= 0.0 && glow <= 0.0) {
        return;
    }
    let frame = standing(basis, v.upright);
    // Its own x, y, z in the effect's frame, and their half extents. A cone is a column lying
    // back along forward: its foot (the far end) ahead, its top (the apex) at the layer's place.
    let (own, half) = if v.cone {
        ([[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]], [v.dimensions[0], v.dimensions[2] * 0.5, v.dimensions[1]])
    } else {
        ([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], v.dimensions)
    };
    let axes = turned_axes(own, v.rotation, 0.0);
    let world = |i: usize| scale(in_frame(&frame, axes[i]), half[i] * s);
    let (x, y, z) = (world(0), world(1), world(2));
    let mut at = add(instance.origin, placed.offset);
    if v.cone {
        // Its middle is half its length on from its apex.
        at = sub(at, y);
    }
    let transform = [[x[0], x[1], x[2], 0.0], [y[0], y[1], y[2], 0.0], [z[0], z[1], z[2], 0.0], [at[0], at[1], at[2], 1.0]];
    // A cone's gas leaves its apex: its own y runs back from its far end, so what a file writes
    // along it is against that (a column's gas travels the way its noise drifts).
    let flow = if v.cone { [v.flow[0], -v.flow[1], v.flow[2]] } else { v.flow };
    let form = |i: usize| v.form[i].at(share).clamp(0.0, 1.0);
    out.volumes.push(
        VfxVolume::new(v.shape, transform, density)
            .with_albedo(v.albedo)
            .with_fire(v.ramp, glow, v.heat.at(share).clamp(0.0, 1.0))
            .with_time(hash(instance.seed, 33, salt) * 10.0)
            .with_noise(v.noise[0], v.noise[1], erosion, v.noise[2])
            .with_flow(flow, v.swirl)
            .with_shape(v.edge, v.hollow.at(share).clamp(0.0, 1.0), v.taper)
            .with_form(form(0), form(1), form(2), form(3))
            .with_rank(instance.rank)
            .with_opacity(instance.volumes.clamp(0.0, 1.0)),
    );
}

/// How long an instance of `effect` let go at `until` shows ([`Instance::until`]).
pub fn lasts_until(library: &Library, effect: EffectId, until: f32) -> f32 {
    last_shown(library.effect(effect), until)
}

/// A layer's mark over its window: laid on the ground under its place (whoever plays it says
/// where that is; else its `ground`), when that is within its `reach` below; its radius, opacity
/// and glow by their curves over the window, sized by the instance (its intensity thickens it and
/// brightens its glow), turned about the up by its seed from the effect's forward.
#[allow(clippy::too_many_arguments)]
fn decal(
    instance: &Instance,
    effect: &Effect,
    layer: &Layer,
    d: &DecalLayer,
    basis: &[[f32; 3]; 3],
    placed: &Placed,
    salt: u64,
    out: &mut Output,
) {
    let Some((_, share)) = window(instance, effect, layer, 0.0) else { return };
    let s = placed.scale;
    let radius = d.radius.at(share) * s;
    let opacity = (d.opacity.at(share) * placed.intensity).clamp(0.0, 1.0);
    if !(radius > 0.0) || opacity <= 0.0 {
        return;
    }
    let place = add(instance.origin, placed.offset);
    let ground = instance
        .ground
        .map(|g| g(place[0], place[2]))
        .filter(|h| h.is_finite())
        .unwrap_or(instance.origin[1] + d.ground * instance.scale);
    if place[1] - ground > d.reach * s {
        return;
    }
    let level = standing(basis, true);
    let angle = d.rotation.pick(hash(instance.seed, 37, salt));
    let right = add(scale(level[0], angle.cos()), scale(level[2], angle.sin()));
    let up = cross([0.0, 1.0, 0.0], right);
    let glow = if d.glows() { scale(d.glow_color, d.glow.at(share).max(0.0) * placed.intensity) } else { [0.0; 3] };
    out.decals.push(Decal {
        kind: d.kind,
        center: [place[0], ground, place[2]],
        right: scale(right, radius),
        up: scale(up, radius),
        depth: d.depth.map_or((radius * 0.5).max(0.3), |depth| depth * s),
        color: d.color,
        opacity,
        seed: seed32(instance.seed, salt),
        glow,
    });
}

/// Particle `i`'s roll `k` (0..1) of emitter `e` of a layer salted `salt`, its burst `burst`
/// particles strong: its own randomness, but where a sphere's burst is laid `even`ly, the two
/// numbers that pick where on it (`birth`'s 3 and 4) are its place in the burst: a golden spiral
/// down the sphere, turned about its up by the seed.
pub(crate) fn roll(seed: u64, salt: u64, i: u64, e: &Emitter, burst: u32, k: u64) -> f32 {
    if e.even && i < u64::from(burst) {
        match k {
            3 => return (i as f32 + 0.5) / burst as f32,
            4 => return (i as f32 * 0.618_034 + hash(seed, salt + 4, u64::MAX)).fract(),
            _ => {}
        }
    }
    hash(seed, salt + k, i)
}
