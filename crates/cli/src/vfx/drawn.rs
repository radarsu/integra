//! What of an effect is drawn at each quality and what that costs, worked out without a renderer
//! ([`drawn`]): the effect is played on the stage `preview` would look at it on (the same framing
//! and camera, so its screens' worth of fill agree with a preview's cost report) at ages over its
//! span, whole and one layer at a time. `explain` says it layer by layer; `catalog` keeps each
//! effect's peak.

use integra_vfx::{Budget, Cost, Effect, Layer, Library, Output, Quality, Role, What, Without};
use serde_json::{Value, json};

use super::round;
use super::stage::{self, Plan};

/// The ages an effect is played at to find its dearest moment, evenly over its span.
const SAMPLES: u32 = 48;

/// One of the game's presets, as an effect is played at it: its name, the effects' quality it
/// names, and whether its renderer draws volumes.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub quality: Quality,
    pub volumetric: bool,
    /// Whether its renderer draws fog (it has volumetric light).
    pub fog: bool,
    /// Whether its renderer simulates (`integra_vfx::Output::simulated`; simulations play at
    /// `high` and `max`).
    pub simulated: bool,
    /// Whether its renderer draws decals (`integra_vfx::Output::draws_decals`): the tools'
    /// renderer is WebGPU's, which draws them at every preset (on WebGL2 what stands in for them
    /// is drawn instead).
    pub decals: bool,
}

/// The presets `plan` plays its effects at.
pub fn presets(plan: &Plan) -> Vec<Preset> {
    let preset = |(name, settings, quality): &(String, integra_render::Settings, Quality)| Preset {
        name: name.clone(),
        quality: *quality,
        volumetric: stage::volumetric(settings),
        fog: stage::fog(settings),
        simulated: stage::simulated(settings) && *quality >= Quality::High,
        decals: stage::decals(settings),
    };
    plan.qualities.iter().map(preset).collect()
}

/// One layer at one quality.
pub struct LayerDrawn {
    /// Why it is not drawn there (none: it is).
    pub skipped: Option<String>,
    /// The share drawn of what it spawns (an emitter thinned by its roles; anything else whole).
    pub kept: f32,
    /// The most it hands over at once, played alone.
    pub peak: Cost,
}

/// An effect at one quality.
pub struct AtQuality {
    /// The game's preset and the effects' quality it names.
    pub preset: String,
    pub quality: Quality,
    /// Whether the preset's renderer draws volumes: `volume` layers are played then, else what
    /// stands in for them.
    pub volumetric: bool,
    /// Whether it draws fog: `fog` layers are played then, else what stands in for them.
    pub fog: bool,
    /// Whether it simulates: simulated layers are stepped then, else played in closed form.
    pub simulated: bool,
    /// Whether it draws decals: `decal` layers are played then, else what stands in for them.
    pub decals: bool,
    /// The most of each count and fill at once, and the age its soft sprites are most at.
    pub peak: Cost,
    pub peak_age: f32,
    /// Each of its layers, in the effect's order.
    pub layers: Vec<LayerDrawn>,
}

/// Why `layer` is not drawn at `quality` by a renderer that draws volumes or not, fog, simulations
/// and decals or not
/// (none: it is), and the share of what it spawns that is.
pub fn gate(layer: &Layer, quality: Quality, volumetric: bool, fog: bool, simulated: bool, decals: bool) -> (Option<String>, f32) {
    // Decals are played only where the renderer draws them and the quality has them
    // (`Quality::draws_decals`: from `medium` up), as `integra_vfx::play` decides; their stand-ins
    // elsewhere.
    let decals = decals && quality.draws_decals();
    if let Some(least) = layer.at_least.filter(|least| quality < *least) {
        return (Some(format!("`at_least` {}", least.name())), 0.0);
    }
    if let Some(below) = layer.below.filter(|below| quality >= *below) {
        return (Some(format!("`below` {}", below.name())), 0.0);
    }
    match (&layer.what, layer.without) {
        (What::Volume(_), _) if !volumetric => return (Some("volumes are not drawn here: its stand-in is".into()), 0.0),
        (What::Fog(_), _) if !fog => return (Some("fog is not drawn here (no volumetric light): its stand-in is".into()), 0.0),
        (_, Some(Without::Volumes)) if volumetric => return (Some("a stand-in: the volume is drawn here".into()), 0.0),
        (_, Some(Without::Fog)) if fog => return (Some("a stand-in: the fog is drawn here".into()), 0.0),
        (_, Some(Without::Simulation)) if simulated => return (Some("a stand-in: the simulation plays here".into()), 0.0),
        (What::Decal(_), _) if !decals => return (Some("decals are not drawn here: its stand-in is".into()), 0.0),
        (_, Some(Without::Decals)) if decals => return (Some("a stand-in: the decal is drawn here".into()), 0.0),
        (What::Sprites(e), _) if e.sim.is_some() && !simulated && e.burst == 0 && e.rate <= 0.0 && e.per_metre <= 0.0 => {
            return (Some("only a simulation's events spawn it, and nothing simulates here: its stand-in is".into()), 0.0);
        }
        _ => {}
    }
    let kept = match &layer.what {
        What::Sprites(_) | What::Debris(_) => layer.role.shares(quality, 1.0).1,
        _ => quality.keeps(layer.role.highest()),
    };
    if kept <= 0.0 {
        let dropped: Vec<&str> = Role::ALL.into_iter().filter(|r| layer.role.share(*r) > 0.0).map(Role::name).collect();
        return (Some(format!("its role ({}) is left out at {}", dropped.join(", "), quality.name())), 0.0);
    }
    // Drawn whole or not at all, but for an emitter and debris.
    (None, if matches!(layer.what, What::Sprites(_) | What::Debris(_)) { kept } else { 1.0 })
}

/// The first effect of `plan` at each of its qualities (see the module docs).
pub fn drawn(library: &Library, plan: &Plan) -> Vec<AtQuality> {
    let subject = &plan.subjects[0];
    let effect = library.effect(subject.effect);
    let aspect = plan.size.0 as f32 / plan.size.1 as f32;
    let mut out = Output::default();
    let mut all = Vec::new();
    for Preset { name: preset, quality, volumetric, fog, simulated, decals } in &presets(plan) {
        let (volumetric, fog, simulated, decals) = (*volumetric, *fog, *simulated, *decals);
        (out.volumetric, out.draws_fog, out.simulated, out.draws_decals) = (volumetric, fog, simulated, decals);
        let mut layers: Vec<LayerDrawn> = effect
            .layers
            .iter()
            .map(|layer| {
                let (skipped, kept) = gate(layer, *quality, volumetric, fog, simulated, decals);
                LayerDrawn { skipped, kept, peak: Cost::default() }
            })
            .collect();

        let (mut peak, mut peak_age, mut most_soft) = (Cost::default(), 0.0, 0);
        for k in 0..=SAMPLES {
            let age = plan.span * k as f32 / SAMPLES as f32;
            let instance = plan.stage.instance(subject, age);
            let camera = plan.stage.camera(subject, age);
            let measured = |only: Option<usize>, out: &mut Output| {
                out.clear();
                out.only = only;
                integra_vfx::play(library, &instance, *quality, out);
                integra_vfx::measure(out, &camera, aspect)
            };
            let cost = measured(None, &mut out);
            if cost.soft() > most_soft {
                (most_soft, peak_age) = (cost.soft(), age);
            }
            peak = peak.most(cost);
            for (index, layer) in layers.iter_mut().enumerate().filter(|(_, l)| l.skipped.is_none()) {
                layer.peak = layer.peak.most(measured(Some(index), &mut out));
            }
        }
        all.push(AtQuality { preset: preset.clone(), quality: *quality, volumetric, fog, simulated, decals, peak, peak_age, layers });
    }
    all
}

/// A cost as a report says it: every count, and the screens' worth to a thousandth.
pub fn rounded(cost: &Cost) -> Value {
    let mut value = json!(cost);
    for screens in ["fill", "surfaces", "surfaces_lit", "distortion", "march"] {
        value[screens] = json!(round(value[screens].as_f64().unwrap_or(0.0), 3));
    }
    value
}

/// What `cost` takes the reference GPU at `quality`'s own picture (`integra_vfx::GpuModel`), as a
/// report says it: the milliseconds in all, and by what is drawn, to a hundredth.
pub fn ms(cost: &Cost, quality: Quality) -> Value {
    let ms = cost.ms(quality);
    let mut parts = json!(ms);
    for value in parts.as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
        *value = json!(round(value.as_f64().unwrap_or(0.0), 3));
    }
    json!({ "total": round(ms.total() as f64, 3), "parts": parts })
}

/// The counts of `cost` that are not nothing, by name.
pub fn counts(cost: &Cost) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    let numbers = [
        ("soft", cost.soft()),
        ("ribbons", cost.ribbons),
        ("points", cost.points),
        ("meshes", cost.meshes),
        ("lights", cost.lights),
        ("distortions", cost.distortions),
        ("volumes", cost.volumes),
        ("decals", cost.decals),
    ];
    for (name, count) in numbers.into_iter().filter(|(_, count)| *count > 0) {
        map.insert(name.into(), json!(count));
    }
    map
}

impl AtQuality {
    /// What it costs at its dearest against what one effect may: the peak, its milliseconds on the
    /// reference GPU at the quality's own picture ([`ms`]), the budget, and what of it is over.
    pub fn cost(&self) -> Value {
        let budget = Budget::of(self.quality);
        json!({
            "quality": self.quality.name(),
            "volumes": self.volumetric,
            "fog": self.fog,
            "simulated": self.simulated,
            "decals": self.decals,
            "peak": rounded(&self.peak),
            "ms": ms(&self.peak, self.quality),
            "peak_age": round(self.peak_age as f64, 3),
            "budget": budget,
            "over": self.peak.over(&budget),
        })
    }

    /// Its layers by name: what each hands over at most, or why it is not drawn.
    pub fn layers(&self, effect: &Effect) -> Vec<Value> {
        effect
            .layers
            .iter()
            .zip(&self.layers)
            .map(|(layer, drawn)| match &drawn.skipped {
                Some(why) => json!({ "layer": layer.name, "drawn": false, "why": why }),
                None => {
                    let mut row = counts(&drawn.peak);
                    row.insert("layer".into(), json!(layer.name));
                    row.insert("drawn".into(), json!(true));
                    row.insert("kept".into(), json!(round(drawn.kept as f64, 2)));
                    // Alone: what is paid once a frame (distortion's copy, the volumes' pass) among it.
                    row.insert("ms".into(), json!(round(drawn.peak.ms(self.quality).total() as f64, 3)));
                    Value::Object(row)
                }
            })
            .collect()
    }
}
