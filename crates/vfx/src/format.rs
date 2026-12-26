//! The files an effect is written in, as they are read once [`crate::expand`] has worked out
//! their params and `use`s (`deny_unknown_fields` everywhere: a misspelt field is an error saying
//! what was meant, never a silent default). [`crate::Library`] resolves their names.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::color::{Color, Gradient, PaintFile};
use crate::curve::{Curve, Range};
use crate::eval::Quality;
use crate::expand::{said, unknown};

/// What a layer is for: what a lower quality may leave out.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Never left out: what a player must see to play (a projectile's core, a burst's flash).
    Gameplay,
    /// What makes the effect itself: thinned at the lowest qualities.
    #[default]
    Identity,
    /// Richness: halved at medium, left out at the lowest.
    Cosmetic,
}

impl Role {
    /// From what is never left out to what is left out first.
    pub const ALL: [Role; 3] = [Role::Gameplay, Role::Identity, Role::Cosmetic];

    /// Its name, as files write it.
    pub fn name(self) -> &'static str {
        match self {
            Role::Gameplay => "gameplay",
            Role::Identity => "identity",
            Role::Cosmetic => "cosmetic",
        }
    }

    /// The role named `name`.
    pub fn named(name: &str) -> Result<Role, String> {
        Role::ALL.into_iter().find(|r| r.name() == name).ok_or_else(|| unknown("role", name, Role::ALL.map(Role::name)))
    }
}

/// What a layer is for, as shares: a layer's `role` is one role (`"identity"`: all of it) or
/// weights (`{ "gameplay": 1, "identity": 2, "cosmetic": 6 }`: a ninth of what it spawns is for
/// play, two ninths make the effect itself, the rest is richness). Held normalised: the three add
/// up to 1.
///
/// At a quality, an emitter spawns only the shares of the roles that quality draws at all (a role
/// dropped is not there, as a layer of it would not be) and thins what it spawns to what those
/// roles keep, the rest standing in ([`Roles::shares`]). A layer that is drawn whole or not at
/// all (a ribbon, a mesh, a light, fog, a volume) is its highest role's ([`Roles::highest`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Roles {
    pub gameplay: f32,
    pub identity: f32,
    pub cosmetic: f32,
}

impl Default for Roles {
    fn default() -> Roles {
        Roles::of(Role::default())
    }
}

impl Roles {
    /// All of it `role`'s.
    pub fn of(role: Role) -> Roles {
        let share = |r: Role| if r == role { 1.0 } else { 0.0 };
        Roles { gameplay: share(Role::Gameplay), identity: share(Role::Identity), cosmetic: share(Role::Cosmetic) }
    }

    /// `role`'s share of it, 0..1.
    pub fn share(&self, role: Role) -> f32 {
        match role {
            Role::Gameplay => self.gameplay,
            Role::Identity => self.identity,
            Role::Cosmetic => self.cosmetic,
        }
    }

    /// The role it is when it is one role's alone.
    pub fn single(&self) -> Option<Role> {
        Role::ALL.into_iter().find(|r| self.share(*r) >= 1.0 - 1e-6)
    }

    /// The highest role with a share of it: what a layer drawn whole or not at all is.
    pub fn highest(&self) -> Role {
        Role::ALL.into_iter().find(|r| self.share(*r) > 0.0).unwrap_or_default()
    }

    /// These shares with no role above `cap`: what is above it becomes `cap`'s (a `use` marked
    /// `cosmetic` demotes everything in it).
    pub fn at_most(&self, cap: Role) -> Roles {
        match cap {
            Role::Gameplay => *self,
            Role::Identity => Roles { gameplay: 0.0, identity: self.gameplay + self.identity, cosmetic: self.cosmetic },
            Role::Cosmetic => Roles::of(Role::Cosmetic),
        }
    }

    /// What of it there is at `quality` for an instance kept by `significance` (0..1,
    /// `Instance::keep`): the share that is there at all (the roles the quality draws; with no
    /// significance, gameplay's alone), and the share drawn (each role's by what the quality keeps
    /// of it, identity's and cosmetic's by the significance too). An emitter spawns the first and
    /// thins it to the second.
    pub fn shares(&self, quality: Quality, significance: f32) -> (f32, f32) {
        let s = significance.clamp(0.0, 1.0);
        let mut present = self.gameplay;
        let mut drawn = self.gameplay;
        for role in [Role::Identity, Role::Cosmetic] {
            let keeps = quality.keeps(role);
            if keeps > 0.0 && s > 0.0 {
                present += self.share(role);
                drawn += self.share(role) * keeps * s;
            }
        }
        (present, drawn)
    }

    /// As a file writes it: a role's name, or the shares.
    pub fn to_json(&self) -> serde_json::Value {
        match self.single() {
            Some(role) => serde_json::Value::from(role.name()),
            None => {
                let mut shares = serde_json::Map::new();
                for role in Role::ALL.into_iter().filter(|r| self.share(*r) > 0.0) {
                    shares.insert(role.name().to_string(), serde_json::Value::from(self.share(role) as f64));
                }
                serde_json::Value::Object(shares)
            }
        }
    }

    fn from_json(value: &serde_json::Value) -> Result<Roles, String> {
        match value {
            serde_json::Value::String(name) => Role::named(name).map(Roles::of),
            serde_json::Value::Object(weights) => {
                let mut roles = Roles { gameplay: 0.0, identity: 0.0, cosmetic: 0.0 };
                for (name, weight) in weights {
                    let role = Role::named(name)?;
                    let weight = weight.as_f64().filter(|w| *w >= 0.0).ok_or_else(|| format!("`{name}`: a weight, 0 or more"))? as f32;
                    match role {
                        Role::Gameplay => roles.gameplay = weight,
                        Role::Identity => roles.identity = weight,
                        Role::Cosmetic => roles.cosmetic = weight,
                    }
                }
                let sum = roles.gameplay + roles.identity + roles.cosmetic;
                if !(sum > 0.0) {
                    return Err("its shares add up to nothing".into());
                }
                Ok(Roles { gameplay: roles.gameplay / sum, identity: roles.identity / sum, cosmetic: roles.cosmetic / sum })
            }
            _ => Err("a role (gameplay, identity, cosmetic) or shares ({ \"gameplay\": 1, \"cosmetic\": 3 })".into()),
        }
    }
}

impl<'de> Deserialize<'de> for Roles {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Roles, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Roles::from_json(&value).map_err(serde::de::Error::custom)
    }
}

/// What a layer may be drawn only without (`"without": "volumes"`, `"without": "fog"`): what it
/// stands in for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Without {
    /// Where the renderer does not draw volumes: the stand-in for a `volume` layer.
    Volumes,
    /// Where the renderer does not draw fog (it has no volumetric light): the stand-in for a
    /// `fog` layer.
    Fog,
    /// Where the renderer does not simulate (`crate::sim`): the stand-in for what a simulated
    /// layer's events spawn, or for a simulation's look.
    Simulation,
    /// Where the renderer draws no decals (`integra_render::Vfx::decals`: below WebGPU): the
    /// stand-in for a `decal` layer (a disc mesh lying on the ground).
    Decals,
}

impl Without {
    pub const ALL: [Without; 4] = [Without::Volumes, Without::Fog, Without::Simulation, Without::Decals];

    /// Its name, as files write it.
    pub fn name(self) -> &'static str {
        match self {
            Without::Volumes => "volumes",
            Without::Fog => "fog",
            Without::Simulation => "simulation",
            Without::Decals => "decals",
        }
    }

    /// What is named `name`.
    pub fn named(name: &str) -> Result<Without, String> {
        Without::ALL
            .into_iter()
            .find(|w| w.name() == name)
            .ok_or_else(|| unknown("thing to be drawn `without`", name, Without::ALL.map(Without::name)))
    }
}

/// The fields every layer has, whatever its kind.
pub const COMMON_FIELDS: [&str; 12] =
    ["name", "kind", "role", "start", "end", "period", "offset", "scale", "intensity", "at_least", "below", "without"];

/// The kinds a layer is one of.
pub const KINDS: [&str; 8] = ["sprites", "ribbon", "mesh", "light", "fog", "volume", "debris", "decal"];

/// One layer: the fields every kind has, and its `kind`'s own (read whole, each kind's fields
/// checked against its own: `serde`'s flattening cannot deny unknown fields).
#[derive(Debug)]
pub struct LayerFile {
    pub name: String,
    pub role: Roles,
    /// When it starts, seconds into the effect.
    pub start: f32,
    /// When its window ends (emitters stop spawning; what they spawned lives on). Absent: the
    /// effect's end.
    pub end: Option<f32>,
    /// Seconds its window's curves run over, again and again (a ribbon's `fade`, a mesh's `scale`
    /// and `alpha`, a light's `intensity`, a volume's `glow`), instead of once over the window:
    /// how a layer that never ends (an aura's) moves. Absent: once over its window, and a window
    /// that never ends reads them at 0. Not a `sprites` layer's: its curves run over each
    /// particle's life.
    pub period: Option<f32>,
    /// Where it is from the effect's origin, in the effect's frame, metres: x right, y up, z
    /// forward. A place, not a size: an instance's scale and a `use`'s fitting move it, the
    /// layer's own `scale` does not (as a ribbon's `to`).
    pub offset: [f32; 3],
    /// Its size, a multiple, as an instance's scale for this layer alone: every length of it
    /// (sizes, radii, widths, lengths, wavelengths, speeds, how far it wanders, how far in front
    /// of the scene it softens, how far a material is drawn out along a ribbon, how far a
    /// distortion bends). Not its times and rates (`life`, `drag`, `spin_rate`, a path's
    /// seconds), not the world's own (`gravity`, the metres of `per_metre`), and not how much of
    /// it there is (`alpha`, `glow`, a light's `intensity`, a fog's or a volume's `density`):
    /// those are `intensity`'s. A mesh's or a volume's `scale` is a curve over its window, read by
    /// its kind.
    pub scale: f32,
    /// Its brightness and how much of it there is, a multiple (as an instance's intensity). A
    /// light's `intensity` is a curve over its window, read by its kind.
    pub intensity: f32,
    /// Drawn at this quality and finer.
    pub at_least: Option<Quality>,
    /// Drawn only at qualities coarser than this.
    pub below: Option<Quality>,
    /// Drawn only where the renderer does not draw this.
    pub without: Option<Without>,
    /// Its `intensity` and its `scale` as formulas over the effect's number inputs (an `"=..."`
    /// naming one, kept by `crate::expand`, without its `=`): worked out as it plays, times its
    /// kind's own (a light's `intensity` curve, a mesh's or a volume's `scale` curve), which a
    /// formula written there stands in for.
    pub intensity_by: Option<String>,
    pub scale_by: Option<String>,
    pub what: WhatFile,
}

impl<'de> Deserialize<'de> for LayerFile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<LayerFile, D::Error> {
        let map = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
        LayerFile::read(map).map_err(serde::de::Error::custom)
    }
}

impl LayerFile {
    /// A layer read from its JSON (nothing left to work out in it). Its errors do not name it:
    /// whoever reads it does.
    pub fn read(mut map: serde_json::Map<String, serde_json::Value>) -> Result<LayerFile, String> {
        fn field<T: serde::de::DeserializeOwned>(
            map: &mut serde_json::Map<String, serde_json::Value>,
            key: &str,
        ) -> Result<Option<T>, String> {
            map.remove(key).map(|v| serde_json::from_value(v).map_err(|e| format!("`{key}`: {e}"))).transpose()
        }
        fn quality(map: &mut serde_json::Map<String, serde_json::Value>, key: &str) -> Result<Option<Quality>, String> {
            let name: Option<String> = field(map, key)?;
            name.map(|n| Quality::named(&n).map_err(|e| format!("`{key}`: {e}"))).transpose()
        }
        let name: String = field(&mut map, "name")?.unwrap_or_default();
        let kind: String =
            field(&mut map, "kind")?.ok_or("it has no `kind` (sprites, ribbon, mesh, light, fog, volume, debris, decal)")?;
        if !KINDS.contains(&kind.as_str()) {
            return Err(unknown("kind", &kind, KINDS));
        }
        let role = field(&mut map, "role")?.unwrap_or_default();
        let start = field(&mut map, "start")?.unwrap_or(0.0);
        let end = field(&mut map, "end")?;
        let period: Option<f32> = field(&mut map, "period")?;
        if period.is_some_and(|p| !(p > 0.0)) {
            return Err("its `period` (seconds) must be above 0".into());
        }
        if period.is_some() && kind == "sprites" {
            return Err("a `sprites` layer has no `period`: its curves run over each particle's life, not over its window".into());
        }
        let offset = field(&mut map, "offset")?.unwrap_or([0.0; 3]);
        // Formulas over the effect's inputs, whatever its kind: worked out as it plays (a light's
        // intensity curve, a mesh's or a volume's scale curve, then 1).
        let mut formula = |key: &str| match map.get(key) {
            Some(serde_json::Value::String(text)) if text.starts_with('=') => {
                let source = text[1..].to_string();
                map.remove(key);
                Some(source)
            }
            _ => None,
        };
        let intensity_by = formula("intensity");
        let scale_by = formula("scale");
        if intensity_by.is_some() && kind == "light" {
            map.insert("intensity".into(), serde_json::Value::from(1.0));
        }
        // A mesh's and a volume's scale and a light's intensity are curves, their kind's own.
        let scale = if kind == "mesh" || kind == "volume" { 1.0 } else { field(&mut map, "scale")?.unwrap_or(1.0) };
        let intensity = if kind == "light" { 1.0 } else { field(&mut map, "intensity")?.unwrap_or(1.0) };
        if !(scale > 0.0) || !(intensity >= 0.0) {
            return Err("its `scale` must be above 0 and its `intensity` 0 or more".into());
        }
        let at_least = quality(&mut map, "at_least")?;
        let below = quality(&mut map, "below")?;
        if below == Some(Quality::Low) || (at_least.is_some() && below.is_some_and(|b| Some(b) <= at_least)) {
            return Err("its `at_least` and `below` leave no quality to draw it at".into());
        }
        let without: Option<String> = field(&mut map, "without")?;
        let without = without.as_deref().map(Without::named).transpose()?;
        // A misspelt common field is among the kind's own by now: both are what was meant.
        let own: Vec<String> = map.keys().cloned().collect();
        let wrong = |e: serde_json::Error| {
            let top = own.iter().any(|key| e.to_string().contains(&format!("unknown field `{key}`")));
            said(&e.to_string(), if top { &COMMON_FIELDS } else { &[] })
        };
        let rest = serde_json::Value::Object(map);
        let what = match kind.as_str() {
            "sprites" => WhatFile::Sprites(serde_json::from_value(rest).map_err(wrong)?),
            "ribbon" => WhatFile::Ribbon(serde_json::from_value(rest).map_err(wrong)?),
            "mesh" => WhatFile::Mesh(serde_json::from_value(rest).map_err(wrong)?),
            "light" => WhatFile::Light(serde_json::from_value(rest).map_err(wrong)?),
            "fog" => WhatFile::Fog(serde_json::from_value(rest).map_err(wrong)?),
            "volume" => WhatFile::Volume(serde_json::from_value(rest).map_err(wrong)?),
            "debris" => WhatFile::Debris(serde_json::from_value(rest).map_err(wrong)?),
            _ => WhatFile::Decal(serde_json::from_value(rest).map_err(wrong)?),
        };
        Ok(LayerFile { name, role, start, end, period, offset, scale, intensity, at_least, below, without, intensity_by, scale_by, what })
    }
}

#[derive(Debug)]
pub enum WhatFile {
    Sprites(Box<EmitterFile>),
    Ribbon(Box<RibbonFile>),
    Mesh(Box<MeshFile>),
    Light(LightFile),
    Fog(FogFile),
    Volume(Box<VolumeFile>),
    Debris(Box<crate::debris::DebrisFile>),
    Decal(Box<DecalFile>),
}

/// `"kind": "sprites"`: an emitter of flipbook frames or procedural sprites, each moving in closed
/// form with its size, alpha, colour, glow and erosion over its life.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EmitterFile {
    /// A flipbook by name (`data/vfx/textures/<name>.json`)...
    #[serde(default)]
    pub book: Option<String>,
    /// ...or a procedural sprite: glow, puff, spark, ring, drop, ripple (soft particles), or
    /// flame, smoke, ember, blaze, bolt, arc, bubble, shard (the elements' effect sprites), or
    /// none (nothing but its `trail`).
    #[serde(default)]
    pub sprite: Option<String>,
    #[serde(default)]
    pub spawn: SpawnFile,
    /// Seconds each lives.
    pub life: Range,
    #[serde(default)]
    pub shape: ShapeFile,
    #[serde(default)]
    pub velocity: VelocityFile,
    /// Metres per second squared, in the world (negative y falls). The world's own: no `scale`
    /// changes it, so what is thrown further by a bigger effect still falls as fast.
    #[serde(default)]
    pub gravity: [f32; 3],
    /// How fast its speed dies away, per second: towards the air's, which moves with the wind as
    /// much as its `wind` says.
    #[serde(default)]
    pub drag: f32,
    /// How much of the wind blowing where it plays (`Instance::wind`) the air it is in moves
    /// with, 0..1 (absent: none, still air): its `drag` carries it towards that (smoke, dust,
    /// leaves leaning and drifting downwind). It needs a `drag`: what has none flies through the
    /// air untouched.
    #[serde(default)]
    pub wind: f32,
    /// A wander: how far (metres) and how fast (per second).
    #[serde(default)]
    pub turbulence: [f32; 2],
    /// Curling air: divergence-free eddies `[strength, scale, evolve]`: about `strength` metres a
    /// second, eddies `scale` metres across, changing `evolve` times a second. In closed form a
    /// particle rides the eddy it was born in as it turns over, never faster than `strength`
    /// (smoke that curls at every quality: loops about `scale / 2π` across, so a bigger `scale`
    /// curls wider); a simulated one rides it as a `curl` flow.
    #[serde(default)]
    pub curl: [f32; 3],
    /// Degrees a second it turns about the effect's up through where it was spawned (a vortex).
    #[serde(default)]
    pub orbit: f32,
    /// How fast it is drawn back towards where it was spawned, per second (gathering).
    #[serde(default)]
    pub attract: f32,
    /// Its radius (half width), metres, over its life...
    #[serde(default)]
    pub size: Curve,
    /// ...times this, picked for each.
    #[serde(default = "one_range")]
    pub size_random: Range,
    /// How much of it there is over its life.
    #[serde(default)]
    pub alpha: Curve,
    /// Its colour over its life: a procedural sprite's colour (any gradient), or a flipbook's
    /// smoke albedo at its birth and its death (at most two colours: its fire's colours are its
    /// `ramp`).
    #[serde(default = "grey")]
    pub color: Gradient,
    /// The ramp a flipbook's hot gas glows through (`data/vfx/ramps.json`).
    #[serde(default)]
    pub ramp: Option<String>,
    /// How brightly it glows over its life (a flipbook through its ramp; a procedural sprite as its
    /// own light).
    #[serde(default = "zero_curve")]
    pub glow: Curve,
    /// How much of a flipbook is eaten away over its life.
    #[serde(default = "zero_curve")]
    pub erosion: Curve,
    /// A flipbook's frames: "life" (spread over its life) or a rate (frames a second, from a
    /// random frame of a looped book).
    #[serde(default)]
    pub frames: FramesFile,
    /// How lit by the scene its smoke is, 0..1.
    #[serde(default)]
    pub lit: Option<f32>,
    /// How far in front of the scene a flipbook fades in, metres (absent: by its size).
    #[serde(default)]
    pub soft: Option<f32>,
    /// Lying flat on the ground (facing up).
    #[serde(default)]
    pub flat: bool,
    /// Degrees it starts turned...
    #[serde(default)]
    pub spin: Range,
    /// ...and degrees a second it turns.
    #[serde(default)]
    pub spin_rate: Range,
    /// Drawn longer along its velocity, seconds of travel (sparks, streaks).
    #[serde(default)]
    pub stretch: f32,
    /// A procedural sprite's own parameter (its core, how ragged); on a liquid book, how dense the
    /// liquid is: 0 clear water (the default), 1 one that hides what is behind it (blood, mud).
    #[serde(default)]
    pub param: Option<f32>,
    /// Held by the effect: what it spawned goes when the effect is let go (a shot's heart, gone as
    /// it strikes) rather than living out its life.
    #[serde(default)]
    pub held: bool,
    /// Riding with the effect: its particles are placed from where the effect's origin is now
    /// rather than from where it was when they were spawned (a shot's heart, an aura's flames).
    #[serde(default)]
    pub attached: bool,
    /// A distortion (heat over a fire, a warp): its flipbook's frames show nothing of their own
    /// but bend what is behind them by their opacity's slopes, this many metres (as seen at their
    /// depth) for every whole it rises over a metre (`integra_render::VfxSprite::distorting`;
    /// drawn only where the renderer's distortion is on). Needs a `book`. Sized with the layer:
    /// one twice as big bends the light twice as far across a rise twice as wide.
    #[serde(default)]
    pub distort: Option<f32>,
    /// A ribbon along each particle's own past path (an explosion's streamers, a firework's
    /// tails). A procedural sprite's only.
    #[serde(default)]
    pub trail: Option<TrailFile>,
    /// Its particles kept and stepped where the renderer simulates (`crate::sim`): colliding,
    /// resting, carried by flow, spawning other layers' particles where they hit or die. Where it
    /// does not, it plays in closed form as if it had none. Not a `gameplay` layer's.
    #[serde(default)]
    pub simulate: Option<crate::sim::SimulateFile>,
}

fn one_range() -> Range {
    Range::constant(1.0)
}

fn grey() -> Gradient {
    Gradient::constant([0.5; 3])
}

fn zero_curve() -> Curve {
    Curve::Constant(0.0)
}

/// How many an emitter spawns, and when.
#[derive(Deserialize, Debug, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpawnFile {
    /// How many at its window's start.
    #[serde(default)]
    pub burst: u32,
    /// How many a second through its window: a number, or an `"=..."` over the effect's number
    /// inputs, worked out as it plays (`"=24 * progress"`: thicker as a channel runs).
    #[serde(default)]
    pub rate: AmountFile,
    /// How many a metre the effect's origin travels (the world's metres: no `scale` changes it).
    #[serde(default)]
    pub per_metre: f32,
    /// The most alive at once (0: as many as spawned).
    #[serde(default)]
    pub most: u32,
}

/// A number as a file writes it where an instance may change it as it plays: a number, or an
/// `"=..."` naming the effect's number inputs (kept by `crate::expand`; held here without its
/// `=`), worked out as each instance is played.
#[derive(Debug, Clone, PartialEq)]
pub enum AmountFile {
    Fixed(f32),
    Formula(String),
}

impl Default for AmountFile {
    fn default() -> AmountFile {
        AmountFile::Fixed(0.0)
    }
}

impl<'de> Deserialize<'de> for AmountFile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<AmountFile, D::Error> {
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Number(n) => Ok(AmountFile::Fixed(n.as_f64().unwrap_or(0.0) as f32)),
            serde_json::Value::String(text) if text.starts_with('=') => Ok(AmountFile::Formula(text[1..].to_string())),
            other => Err(serde::de::Error::custom(format!("{other}: a number, or an \"=...\" naming the effect's inputs"))),
        }
    }
}

/// Where an emitter's particles are born.
#[derive(Deserialize, Debug, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShapeFile {
    /// point, sphere, disc (flat, facing up), ring (its rim), cone (from its apex), line (along
    /// forward), box (through a box of `size`: flat, a floor; thin, a sheet), path (along where
    /// the effect's origin was over the last `length` seconds).
    #[serde(default)]
    pub kind: Option<String>,
    /// Metres.
    #[serde(default)]
    pub radius: f32,
    /// A cone's half angle, degrees.
    #[serde(default)]
    pub angle: f32,
    /// A line's length, metres; a path's, seconds of where the effect's origin was.
    #[serde(default)]
    pub length: f32,
    /// A box's size across (x), up (y) and along (z) the effect's frame, metres, centred on the
    /// layer's place: `[4, 0, 3]` a floor, `[3, 2, 0]` a sheet facing forward.
    #[serde(default)]
    pub size: [f32; 3],
    /// Spawned on its surface rather than through it.
    #[serde(default)]
    pub surface: bool,
    /// A `sphere`'s burst laid evenly over it (a golden spiral by each one's place in the burst,
    /// turned by the instance's seed) rather than at random, without clumps and gaps: a
    /// firework's stars. Expanded on the CPU.
    #[serde(default)]
    pub even: bool,
    /// On the body the effect plays on (`crate::body`): `surface` (its whole skin) or `bones` (the
    /// skin the `bones` named move); `radius` metres out from the skin along its normal. An emitter's
    /// only; `kind` is then left out.
    #[serde(default)]
    pub body: Option<String>,
    /// The bones a `bones` body shape spawns on (the character's own names: `hand.l`, `forearm.r`).
    #[serde(default)]
    pub bones: Vec<String>,
}

/// How an emitter's particles set off.
#[derive(Deserialize, Debug, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VelocityFile {
    /// Metres a second.
    #[serde(default)]
    pub speed: Range,
    /// outward (from the shape's middle), up, down, forward, back, random, or [x, y, z] in the
    /// effect's frame.
    #[serde(default)]
    pub direction: Option<serde_json::Value>,
    /// Degrees it strays from that, at most.
    #[serde(default)]
    pub spread: f32,
    /// How much of the origin's own velocity it carries, 0..1.
    #[serde(default)]
    pub inherit: f32,
}

/// A flipbook's frames: `"life"`, or frames a second.
#[derive(Deserialize, Debug, Default)]
#[serde(untagged)]
pub enum FramesFile {
    #[default]
    Life,
    Rate(f32),
    Named(String),
}

/// A particle's trail: a ribbon along where it has been over the last `length` seconds (never
/// before its birth), with a ribbon's material.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TrailFile {
    /// Seconds of its path it trails.
    pub length: f32,
    /// How many pieces it is drawn in (an arc's are as many as its kinks ask).
    #[serde(default = "eight")]
    pub segments: u32,
    /// Its width from its head (0) to its tail (1), a multiple of the particle's diameter.
    #[serde(default = "tapering")]
    pub width: Curve,
    /// How much of it there is from its head to its tail, times the particle's own alpha.
    #[serde(default = "tapering")]
    pub alpha: Curve,
    /// What its material's light is multiplied by.
    #[serde(default = "paint_white")]
    pub color: PaintFile,
    /// Material units a metre along it at the layer's authored size (u is the distance the
    /// particle has travelled): drawn out with the layer's size, as its width is.
    #[serde(default = "one")]
    pub u_scale: f32,
    pub material: MaterialFile,
}

fn eight() -> u32 {
    8
}

fn tapering() -> Curve {
    Curve::Even(vec![1.0, 0.0])
}

/// `"kind": "ribbon"`: a strip along where the effect's origin was, or from it to somewhere, with
/// a scrolling, eroding material.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RibbonFile {
    /// path (where the origin was over the last `length` seconds), wave (that path, swaying side
    /// to side: a serpent), helix (coiling round it), line (straight from the origin to the
    /// target), arc (to the target as lightning goes: a jagged white-hot channel in its glow, struck
    /// again and again, forked).
    #[serde(default = "path")]
    pub source: String,
    /// Seconds of the path it trails; a line's or an arc's length, metres, where there is no
    /// target and no `to`.
    #[serde(default = "half")]
    pub length: f32,
    /// How many pieces it is drawn in.
    #[serde(default = "segments")]
    pub segments: u32,
    /// A wave's or a helix's reach from the path, metres; an arc's stray from its line, metres.
    #[serde(default)]
    pub amplitude: f32,
    /// A wave's up-and-down reach from the path, metres, at half its side-to-side rate (a serpent
    /// rising and dipping as it sways). Absent: 0.35 of its `amplitude`.
    #[serde(default)]
    pub rise: Option<f32>,
    /// A wave's or a helix's wavelength, metres along; the metres between an arc's kinks.
    #[serde(default = "one")]
    pub wavelength: f32,
    /// How fast a wave or a helix travels, waves a second; how many times a second an arc is struck,
    /// each stroke flaring and dying away down the same channel but for its fine kinks (0: it holds,
    /// steady). 8 to 14 for lightning.
    #[serde(default)]
    pub speed: f32,
    /// A wave's or a helix's phase (0..1, so ribbons alike sway apart); what an arc's shape is
    /// rolled from (arcs alike with phases apart differ).
    #[serde(default)]
    pub phase: f32,
    /// How many thinner, dimmer forks leave an arc: most of them short, the long ones forking again.
    #[serde(default)]
    pub branches: u32,
    /// How many strokes of an arc there are (0: as many as its window holds): after the last,
    /// what is left is its afterimage, faint, for its `fade` to end.
    #[serde(default)]
    pub strikes: u32,
    /// How wide an arc's white-hot channel is, a share of its `width`, which is its glow's (0:
    /// a glow alone).
    #[serde(default)]
    pub core: Option<f32>,
    /// How bright an arc is, a multiple.
    #[serde(default)]
    pub heat: Option<f32>,
    /// The light an arc throws on the scene, struck as it is and gone when it is: how bright at 1 m,
    /// and the metres where it has faded. It hangs a little short of where the arc strikes.
    #[serde(default)]
    pub light: Option<[f32; 2]>,
    /// Where a line or an arc ends, metres in the effect's frame from its origin (a bolt from the
    /// sky: `offset` above, `to` the ground). Absent: the instance's target, or `length` metres
    /// along forward. A place, as `offset` is: an instance's scale and a `use`'s fitting move it,
    /// the layer's own `scale` does not.
    #[serde(default)]
    pub to: Option<[f32; 3]>,
    /// Width (metres) along it, from its head (0) to its tail (1).
    #[serde(default)]
    pub width: Curve,
    /// How much of it there is along it, head to tail.
    #[serde(default)]
    pub alpha: Curve,
    /// How much of it there is over its window.
    #[serde(default)]
    pub fade: Option<Curve>,
    /// What its material's light is multiplied by.
    #[serde(default = "paint_white")]
    pub color: PaintFile,
    /// Material units a metre along it at the layer's authored size: drawn out with the layer's
    /// size, as its width is, so its pattern keeps its shape.
    #[serde(default = "one")]
    pub u_scale: f32,
    /// Lying flat (facing up) rather than facing the eye. An arc: running over the ground, its kinks
    /// sideways and hardly up or down (it still faces the eye).
    #[serde(default)]
    pub flat: bool,
    /// What it shows. Every ribbon has one but an arc, which is light and nothing else.
    #[serde(default)]
    pub material: Option<MaterialFile>,
    /// A distortion: its material's amount bends what is behind it, this strength (as an
    /// emitter's `distort`, sized with the layer as that is); its ramp and light are not drawn.
    #[serde(default)]
    pub distort: Option<f32>,
}

fn path() -> String {
    "path".into()
}

fn half() -> f32 {
    0.5
}

fn segments() -> u32 {
    24
}

fn one() -> f32 {
    1.0
}

fn paint_white() -> PaintFile {
    PaintFile::WHITE
}

/// `"kind": "mesh"`: a parametric shape placed in the effect's frame, growing, spinning and
/// revealed over its window, with a material.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MeshFile {
    /// sphere, tube, band, dome, spiral, disc, crescent (`integra_render::VfxShape`).
    pub shape: String,
    /// The shape's own four numbers, as `integra_render::VfxShape` says.
    #[serde(default)]
    pub params: Option<[f32; 4]>,
    /// Its size over its window (a multiple of `dimensions`).
    #[serde(default)]
    pub scale: Curve,
    /// Its size along x, y, z of its own space, metres.
    #[serde(default = "ones")]
    pub dimensions: [f32; 3],
    /// Degrees it is turned about x, y, z in the effect's frame (y, then x, then z).
    #[serde(default)]
    pub rotation: [f32; 3],
    /// Degrees a second it turns about its own y.
    #[serde(default)]
    pub spin: f32,
    /// Upright in the world (y up) rather than in the effect's frame.
    #[serde(default)]
    pub upright: bool,
    /// What its material's light is multiplied by.
    #[serde(default = "paint_white")]
    pub color: PaintFile,
    /// How much of it there is over its window.
    #[serde(default)]
    pub alpha: Curve,
    /// How broken it is (0: whole and even .. 1: shreds), a `band`, a `tube`, a `sphere` or a `dome`:
    /// out of round, with stretches of it missing; a band's crest frays and its tail is long here and
    /// gone there, a wall is torn along its top. No blast's front is a drawn circle or a ball of glass:
    /// a band is whole (0) only where someone drew it (a seal, a mark), a sphere where it is a body (a
    /// drop, an orb). Absent: 0.6 for a band, 0 for the rest.
    #[serde(default)]
    pub broken: Option<f32>,
    /// The share of its u drawn over its window: from, to.
    #[serde(default)]
    pub reveal: Option<[Curve; 2]>,
    pub material: MaterialFile,
    /// A distortion (a shockwave's front, a portal's ripples): its material's amount bends what
    /// is behind it, this strength (as an emitter's `distort`, sized with the mesh as that is);
    /// its ramp and light are not drawn.
    #[serde(default)]
    pub distort: Option<f32>,
}

fn ones() -> [f32; 3] {
    [1.0; 3]
}

/// `"kind": "light"`: a point light over its window.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LightFile {
    #[serde(default = "paint_white")]
    pub color: PaintFile,
    /// Over its window, as a multiple of `color` at 1 m.
    pub intensity: Curve,
    /// Metres where it has faded, over its window.
    pub radius: Curve,
    /// How much it flickers, 0..1.
    #[serde(default)]
    pub flicker: f32,
}

/// `"kind": "decal"`: a mark projected onto the ground where the effect meets it, and onto what
/// stands there (`integra_render::Decal`): a scorch glowing with embers as it cools, fissures,
/// frost, a wet patch, a splatter. Laid on the ground under its place (the ground whoever plays it says:
/// `Instance::ground`), round, turned by its seed. Drawn only where the renderer draws decals
/// (WebGPU): give it a stand-in beside it marked `"without": "decals"`.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DecalFile {
    /// scorch, fissures, frost, wet, splatter (`crate::MARKS`).
    pub mark: String,
    /// Metres from its middle to its ragged rim, over its window.
    pub radius: Curve,
    /// How much of it there is over its window (0..1): how it comes, holds and goes.
    #[serde(default = "one_curve")]
    pub opacity: Curve,
    /// Its colour: a scorch's char, what fissures' walls or wet ground darken to, frost's ice, a splatter's liquid.
    /// Absent: its mark's own.
    #[serde(default)]
    pub color: Option<Color>,
    /// How brightly it glows from within over its window (a scorch's embers, light down fissures),
    /// a multiple of `glow_color`; as it falls the glow draws in to the mark's heart. Frost, a
    /// wet patch and a splatter give off no light.
    #[serde(default = "zero_curve")]
    pub glow: Curve,
    /// The light it glows with (HDR: a black body's temperature reads as embers).
    #[serde(default = "embers")]
    pub glow_color: Color,
    /// Degrees it is turned about the up, picked by its seed for each instance.
    #[serde(default = "any_turn")]
    pub rotation: Range,
    /// How far it reaches through what it lies on, metres either side of the ground under it
    /// (sized with it). Absent: half its radius, and at least 0.3 m.
    #[serde(default)]
    pub depth: Option<f32>,
    /// Where the ground is, metres up from the effect's origin (negative: below it), where
    /// whoever plays it gives no ground (as a `debris` layer's).
    #[serde(default)]
    pub ground: f32,
    /// How far under its place the ground may be for it to be laid there, metres (sized with
    /// it): a burst in the air leaves no mark.
    #[serde(default = "two")]
    pub reach: f32,
}

fn embers() -> Color {
    Color([1.0, 0.32, 0.06])
}

fn any_turn() -> Range {
    Range { least: 0.0, most: 360.0 }
}

/// `"kind": "fog"`: a body of fog filling the air over the layer's window
/// (`integra_render::FogBlob`): a smoke screen, a dust storm, a fire wall's glowing heat. Drawn
/// only where the renderer's volumetric light is on (the finest qualities): give it a stand-in
/// beside it marked `"without": "fog"`.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FogFile {
    /// Metres it fills round its place, over its window.
    pub radius: Curve,
    /// How much light it takes out a metre at its heart, over its window (1: a metre lets a third
    /// through).
    pub density: Curve,
    /// What it scatters of the light falling on it.
    #[serde(default = "smoke")]
    pub albedo: Color,
    /// The light it gives off a metre at its heart (HDR)...
    #[serde(default = "black")]
    pub emission: Color,
    /// ...times this, over its window.
    #[serde(default = "one_curve")]
    pub glow: Curve,
    /// 0..1: how much it is broken up into billows.
    #[serde(default = "half")]
    pub noise: f32,
}

fn smoke() -> Color {
    Color([0.6; 3])
}

fn black() -> Color {
    Color([0.0; 3])
}

fn one_curve() -> Curve {
    Curve::Constant(1.0)
}

/// `"kind": "volume"`: a body of gas marched through for every pixel it covers
/// (`integra_render::VfxVolume`): the heart of a burst, a breath of fire, a cloud of smoke. It has
/// depth: seen rightly from every side and from inside. Drawn only where the renderer draws
/// volumes (the finest qualities): give it a stand-in beside it marked `"without": "volumes"`.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VolumeFile {
    /// ball (thickest at its heart); column (a pillar along its own y); cone (its apex at the
    /// layer's `offset`, opening along the effect's forward: a breath of fire); ring (lying flat:
    /// a shockwave's dust).
    pub shape: String,
    /// Its half extents along x, y, z of its own space, metres. A cone's: its far end's radius
    /// across, its far end's radius up, its length.
    #[serde(default = "ones")]
    pub dimensions: [f32; 3],
    /// A column's top's radius as a share of its foot's (absent: 1, straight); a cone's apex's
    /// radius as a share of its far end's (absent: 0.15); a ring's tube's thickness as a share of
    /// its radius (absent: 0.25). A ball has none.
    #[serde(default)]
    pub taper: Option<f32>,
    /// Its size over its window (a multiple of `dimensions`).
    #[serde(default)]
    pub scale: Curve,
    /// Degrees it is turned about x, y, z in the effect's frame (y, then x, then z).
    #[serde(default)]
    pub rotation: [f32; 3],
    /// Upright in the world (y up) rather than in the effect's frame.
    #[serde(default)]
    pub upright: bool,
    /// How much light its smoke takes out a metre at its heart, over its window (1: a metre lets a
    /// third through; 0: fire only).
    #[serde(default)]
    pub density: Curve,
    /// What its smoke scatters of the light falling on it.
    #[serde(default = "mid_grey")]
    pub albedo: Color,
    /// The ramp its hot gas glows through (needed where it has `glow`).
    #[serde(default)]
    pub ramp: Option<String>,
    /// How brightly its hot gas glows over its window, a multiple of the ramp's light (0: cold
    /// smoke).
    #[serde(default = "zero_curve")]
    pub glow: Curve,
    /// 0..1 over its window: how much of it is hot (0: only its very heart, 1: out to its skin).
    #[serde(default = "half_curve")]
    pub heat: Curve,
    #[serde(default)]
    pub noise: VolumeNoiseFile,
    /// 0..1 over its window: how much of it is eaten away (a cloud thinning out as it dies).
    #[serde(default = "zero_curve")]
    pub erosion: Curve,
    /// How its noise drifts through it, units of its own space a second (rising: +y). A cone's:
    /// across, along it away from its apex (the way its gas travels: the breath leaving the
    /// mouth), up.
    #[serde(default = "rising")]
    pub flow: [f32; 3],
    /// Degrees a second its noise turns about its own y (a vortex).
    #[serde(default)]
    pub swirl: f32,
    /// 0..1: how softly it thins towards its skin (0: of a piece to its skin, 1: thinning all the
    /// way from its heart).
    #[serde(default = "soft_edge")]
    pub edge: f32,
    /// 0..1 over its window: how hollow it is (0 solid, 0.8 a thin skin: a blast's front).
    #[serde(default = "zero_curve")]
    pub hollow: Curve,
    /// 0..1 over its window: how much of its heat a column's or a cone's gas has lost by its far
    /// end, the way its `flow` sends it (0: as hot all along; 1: cold there, dark smoke leaving a
    /// flame).
    #[serde(default = "zero_curve")]
    pub cool: Curve,
    /// 0..1 over its window: how much a column or a cone breaks up the way its gas travels (0: the
    /// same all along; 1: of a piece and smooth where it comes from, a jet, its billows growing
    /// along it, torn into separate tongues by its far end).
    #[serde(default = "zero_curve")]
    pub thin: Curve,
    /// 0..1 over its window: how ragged it is, its surface torn by finer noise and its wisps (a
    /// low `noise.billow`) drawn into sharp filaments (0: rounded; 1: licking tongues, streaming
    /// threads of energy).
    #[serde(default = "zero_curve")]
    pub ragged: Curve,
    /// 0..1 over its window: the radius (a share of its own) of a core at its hottest and densest
    /// whatever its `heat` and however `hollow` it is: an orb's blinding heart, the bright axis of
    /// a jet where it comes from (0: none).
    #[serde(default = "zero_curve")]
    pub core: Curve,
}

fn mid_grey() -> Color {
    Color([0.5; 3])
}

fn half_curve() -> Curve {
    Curve::Constant(0.5)
}

fn rising() -> [f32; 3] {
    [0.0, 0.3, 0.0]
}

fn soft_edge() -> f32 {
    0.6
}

/// The noise that breaks a volume up.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VolumeNoiseFile {
    /// How many billows lie across its radius.
    #[serde(default = "two")]
    pub scale: f32,
    /// 0..1, their kind: 0 wisps and streaks, 1 rounded billows (a cauliflower).
    #[serde(default = "billowed")]
    pub billow: f32,
    /// 0..1: how much the noise is turned over on itself.
    #[serde(default = "warped")]
    pub warp: f32,
}

impl Default for VolumeNoiseFile {
    fn default() -> VolumeNoiseFile {
        VolumeNoiseFile { scale: two(), billow: billowed(), warp: warped() }
    }
}

fn two() -> f32 {
    2.0
}

fn billowed() -> f32 {
    0.7
}

fn warped() -> f32 {
    0.3
}

/// What a ribbon, a mesh or a trail shows: a channel of a mask texture scrolling over it, turned
/// into light by a ramp, eroded and distorted by a second channel.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MaterialFile {
    /// A texture by name, and its channel by name (or 0..3).
    pub texture: String,
    #[serde(default)]
    pub channel: Option<serde_json::Value>,
    /// How fast it scrolls along u and v, a second.
    #[serde(default)]
    pub scroll: [f32; 2],
    /// How many times it repeats along u and v.
    #[serde(default = "ones2")]
    pub tiling: [f32; 2],
    #[serde(default)]
    pub distort: Option<SecondFile>,
    /// The ramp its amount glows through (absent only for a distortion's).
    #[serde(default)]
    pub ramp: Option<String>,
    /// How bright it is, a multiple of the ramp's light.
    #[serde(default = "one")]
    pub intensity: f32,
    /// How much it hides what is behind it (0: light added; 1: an over-composite).
    #[serde(default)]
    pub opacity: f32,
    /// How much of it is eaten away, 0..1.
    #[serde(default)]
    pub erosion: f32,
    /// Softness towards its edges across (0 hard .. 1 from the middle).
    #[serde(default = "half")]
    pub edge: f32,
    /// Fade along u, a power (0: none).
    #[serde(default)]
    pub fade: f32,
    /// Brighter where seen edge on, a power (0: none; negative: where seen face on, thinning to
    /// nothing at its outline: a distortion's lens).
    #[serde(default)]
    pub rim: f32,
    /// Only its side facing the eye is drawn.
    #[serde(default)]
    pub one_sided: bool,
    /// 0..1: how much of it is a body lit by the scene rather than a glow (0, the default: its
    /// ramp's light alone; 1: its `color` an albedo lit by the sun through its shadows, the sky
    /// and the local lights, by its normal, its ramp drawing nothing): a rock shell, an ice spike,
    /// a sheet of water, a mud wave (`integra_render::VfxMaterial::lit`).
    #[serde(default)]
    pub lit: f32,
    /// How far its channel's slopes tilt the normal a `lit` material is shaded by: the share of a
    /// tile its height rises over a tile for a whole of the channel (0: flat; about 0.05 to 0.2
    /// gives a surface form). Its hollows are a little darker by as much.
    #[serde(default)]
    pub relief: f32,
}

fn ones2() -> [f32; 2] {
    [1.0; 2]
}

/// A material's second channel: what bends and eats away its first.
#[derive(Deserialize, Debug)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SecondFile {
    pub texture: String,
    #[serde(default)]
    pub channel: Option<serde_json::Value>,
    #[serde(default)]
    pub scroll: [f32; 2],
    /// How far it pushes the main texture about.
    #[serde(default)]
    pub strength: f32,
    /// How much it eats away, 0..1.
    #[serde(default)]
    pub erode: f32,
}

/// `data/vfx/textures/<name>.json`, as the baker writes it.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct TextureFile {
    pub kind: String,
    /// What it is a picture of and what it is for (and what it is not for), as its recipe says:
    /// what an author picks it by.
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub cols: u32,
    #[serde(default)]
    pub rows: u32,
    #[serde(default)]
    pub frames: u32,
    #[serde(default)]
    pub fps: f32,
    #[serde(default, rename = "loop")]
    pub looped: bool,
    /// Whether a flipbook's frames carry the light of hot gas (absent: they do). One baked
    /// without (smoke alone) has nothing for a `ramp` to colour or a `glow` to brighten.
    #[serde(default = "yes")]
    pub emissive: bool,
    /// How far into a film (0..1) a layer that plays it over its life opens it: past the first
    /// frames of one that begins as a small hard-edged body, where the layer's own size grows it.
    #[serde(default)]
    pub opens: f32,
    /// Whether its frames read one way alone (a wave breaking to the right, air blowing to the right):
    /// its sprites are drawn as they are, where any other book's are mirrored and leaned at random.
    #[serde(default)]
    pub one_way: bool,
    #[serde(default)]
    pub motion_scale: f32,
    #[serde(default)]
    pub pivot: [f32; 2],
    /// Whether a mask tiles (the baker's record: read so a texture file is checked whole).
    #[serde(default)]
    #[allow(dead_code)]
    pub tile: bool,
    #[serde(default)]
    pub channels: Vec<String>,
    /// The recipe it was baked from (the baker's record).
    #[serde(default)]
    #[allow(dead_code)]
    pub recipe: String,
    pub layers: Vec<String>,
}

fn yes() -> bool {
    true
}

/// `data/vfx/ramps.json`: name → ramp.
pub type RampsFile = BTreeMap<String, RampFile>;

/// One ramp: its stops, each `[position 0..1, colour]` (linear light, HDR: a colour written any
/// way a [`Color`] is), or `{ "about": "what it is for", "stops": [...] }` (as a param is its
/// default, or its default with what it is for).
#[derive(Debug)]
pub struct RampFile {
    /// What it is for: the fire, the element or the look it colours (nothing where its file says
    /// nothing).
    pub about: String,
    pub stops: Vec<(f32, Color)>,
}

impl<'de> Deserialize<'de> for RampFile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<RampFile, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Described {
            #[serde(default)]
            about: String,
            stops: Vec<(f32, Color)>,
        }
        let value = serde_json::Value::deserialize(d)?;
        let ramp = if value.is_object() {
            serde_json::from_value::<Described>(value).map(|d| RampFile { about: d.about, stops: d.stops })
        } else {
            serde_json::from_value(value).map(|stops| RampFile { about: String::new(), stops })
        };
        ramp.map_err(|e| serde::de::Error::custom(said(&e.to_string(), &[])))
    }
}

/// One beat of an effect (its file's `beats`): what must command the picture while it lasts, as
/// `integra vfx preview` measures it at every quality and over both backdrops (the lead's share of
/// what is seen against its rivals'), naming the moment, the camera and the frame where it loses.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BeatFile {
    /// What findings call it (`"contact"`, `"flight"`). Absent: `beat <its place>`.
    #[serde(default)]
    pub name: String,
    /// What must dominate: layers, or `use`s for every layer each brought, by name as `explain`
    /// and the catalog list them (`"fire-burst"` is every `fire-burst/...` layer). Lights are
    /// never measured: their light on the ground is not the effect's body.
    pub lead: Vec<String>,
    /// Its window, seconds into the effect.
    #[serde(default)]
    pub start: f32,
    /// Absent: the effect's end.
    #[serde(default)]
    pub end: Option<f32>,
    /// What it must dominate, named as `lead` is. Absent: every other layer of the effect.
    #[serde(default)]
    pub over: Vec<String>,
    /// How it dominates: `body` (the default), it visibly makes more of the effect's body than its
    /// rivals do (the larger thing); `light`, the picture is brighter where it shows than where they
    /// show (the brighter thing, whatever its size).
    #[serde(default)]
    pub by: Measure,
}

/// How a beat's lead is held against its rivals (`BeatFile::by`).
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Measure {
    /// The pixels of the effect's body each visibly changes (taking it away moves them as far as
    /// a body differs from the stage): the larger thing on screen.
    #[default]
    Body,
    /// How bright the picture is where each shows (the linear luminance the brightest tenth of the
    /// pixels of the body it visibly changes reaches): the brighter thing on screen, whatever its
    /// size.
    Light,
}

impl Measure {
    pub const ALL: [Measure; 2] = [Measure::Body, Measure::Light];

    /// Its name, as files write it.
    pub fn name(self) -> &'static str {
        match self {
            Measure::Body => "body",
            Measure::Light => "light",
        }
    }
}
