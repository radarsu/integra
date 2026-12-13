//! The rule table, as data: what exists (stimuli, materials, statuses) and what happens when a
//! stimulus meets each (rules). A file is parsed into [`Rules`] (names, validated references,
//! presentation `look`s) and put into a world at tick 0: the field's [`Settings`] as a resource,
//! the four definition tables as the world's tables (`integra_kernel::table`: content nodes the
//! world names by hash, sent to a client once rather than in every state), read back as [`Defs`]
//! (shared, decoded once per table). Like any other state, a fork or an agent can retune them
//! between ticks (`World::set_table`, `--set table/reactions.Rule/<n>`), and a recording carries
//! the values it ran with.
//!
//! See the crate documentation for the format.

use bytemuck::{Pod, Zeroable};
use integra_kernel::{Component, Table, World};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// A reference to a definition by index, or none: what plain-data definitions hold instead of an
/// `Option<usize>`. Stored as index + 1 (0: none); shown to JSON tools as the index, or `null`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug, Pod, Zeroable)]
#[repr(transparent)]
pub struct Ref(pub u32);

impl Ref {
    pub const NONE: Ref = Ref(0);

    pub fn to(index: usize) -> Ref {
        Ref(index as u32 + 1)
    }

    pub fn get(self) -> Option<usize> {
        self.0.checked_sub(1).map(|i| i as usize)
    }

    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

impl From<Option<usize>> for Ref {
    fn from(index: Option<usize>) -> Ref {
        index.map_or(Ref::NONE, Ref::to)
    }
}

impl Serialize for Ref {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.get().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Ref {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Option::<usize>::deserialize(d)?.into())
    }
}

/// Which layer of the field a material fills.
pub mod layer {
    /// Surfaces: what lies on the ground (a puddle, a fire, ice).
    pub const GROUND: u32 = 0;
    /// Clouds: what hangs in the air above it (steam, smoke).
    pub const AIR: u32 = 1;
}

/// What a [`Rule`] reacts with.
pub mod scope {
    /// The ground layer of a cell.
    pub const GROUND: u32 = 0;
    /// The air layer of a cell.
    pub const AIR: u32 = 1;
    /// An entity's statuses.
    pub const ENTITY: u32 = 2;
}

/// How a [`Rule`] matches what it reacts with (`Rule::on_kind`).
pub mod on {
    /// One material (field rules) or one status (entity rules): `Rule::on`.
    pub const ONE: u32 = 0;
    /// An empty layer, or an entity with no status.
    pub const NOTHING: u32 = 1;
    /// Any material present (field rules); always (entity rules).
    pub const ANYTHING: u32 = 2;
}

/// What a material or status does to an entity in it or with it. The engine only combines them
/// ([`Effects::combine`]: harm adds, scales multiply); what they mean is the game's business (harm
/// as damage a second, `move_scale` on its movement speed, `traction` on how fast its feet grip).
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Effects {
    pub harm: f32,
    pub move_scale: f32,
    pub traction: f32,
}

impl Default for Effects {
    fn default() -> Self {
        Effects::NEUTRAL
    }
}

impl Effects {
    /// No effect at all.
    pub const NEUTRAL: Effects = Effects { harm: 0.0, move_scale: 1.0, traction: 1.0 };

    pub fn combine(self, other: Effects) -> Effects {
        Effects {
            harm: self.harm + other.harm,
            move_scale: self.move_scale * other.move_scale,
            traction: self.traction * other.traction,
        }
    }
}

/// The field's geometry and the engine's limits, as a resource.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Settings {
    /// The side of a cell, in metres.
    pub cell: f32,
    /// How tall a cloud stands above the ground under it, in metres.
    pub cloud_height: f32,
    /// How far apart (vertically, metres) two surfaces must be to be different levels: a puddle on
    /// a platform and the floor under it.
    pub level_tolerance: f32,
    /// The most chained applications (rules that `emit`) one tick processes: a bound on any chain
    /// reaction, however the rules are written.
    pub chain_limit: u32,
}

impl Component for Settings {
    const NAME: &'static str = "reactions.Settings";
}

/// A stimulus: what an action applies to the world (heat, water, a current, a gust).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Stimulus {
    /// The stimulus whose rules apply where this one has none of its own (an explosion is heat,
    /// and more).
    pub fallback: Ref,
}

impl Component for Stimulus {
    const NAME: &'static str = "reactions.Stimulus";
}

/// A material: what fills one layer of a cell.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Material {
    /// [`layer`].
    pub layer: u32,
    /// How long it lasts, in ticks (0: until something changes it).
    pub duration_ticks: u32,
    /// What it becomes when its time is up (same layer; none: it is gone)...
    pub decays_to: Ref,
    /// ...and the cloud it leaves above (ground materials only): a fire's smoke.
    pub leaves: Ref,
    /// The stimulus it applies, every tick, to entities in it.
    pub contact: Ref,
    /// The stimulus it spreads to the four neighbouring cells of its layer, every `emit_every`
    /// ticks with probability `emit_chance` each time, for its first `emit_for` ticks (0: all its
    /// life): fire running along oil, a current racing through a puddle and dying out behind its
    /// front.
    pub emit: Ref,
    pub emit_every: u32,
    pub emit_chance: f32,
    pub emit_for: u32,
    /// The game's tags (bits, named by [`Rules::tag`]): what it is to the game (opaque, …).
    pub tags: u32,
    pub effects: Effects,
    /// 1: a kind of bare ground (grass, rock, sand): what a host's ground is made of, never what a
    /// cell holds. Rules may name it; where none for a stimulus does, the rules for `nothing`
    /// apply (bare ground is nothing to them), and nothing touches a body standing on it.
    pub bare: u32,
}

impl Component for Material {
    const NAME: &'static str = "reactions.Material";
}

/// A status: a state an entity is in (wet, burning, stunned).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Status {
    /// How long it lasts, in ticks (0: until a rule removes it).
    pub duration_ticks: u32,
    /// The stimulus it applies to the ground under its bearer every `emit_every` ticks, for its
    /// first `emit_for` ticks (0: all along): a burning body sets fire to the oil it runs through.
    pub emit: Ref,
    pub emit_every: u32,
    pub emit_for: u32,
    pub tags: u32,
    pub effects: Effects,
}

impl Component for Status {
    const NAME: &'static str = "reactions.Status";
}

/// One rule: when stimulus `when` meets `on` (in `scope`), what happens. Rules are tried in order
/// (see the crate documentation); which fields mean something depends on the scope.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Rule {
    /// The stimulus (index).
    pub when: u32,
    /// [`scope`].
    pub scope: u32,
    /// [`on`], and the material or status it names.
    pub on_kind: u32,
    pub on: Ref,
    /// Field: the layer becomes this material (with its duration, or `duration_ticks`)...
    pub becomes: Ref,
    /// ...or is emptied (1)...
    pub clear: u32,
    /// ...and (ground rules) a cloud rises above it.
    pub air: Ref,
    /// Entity: a status is added (unless the entity is immune; for its duration, or
    /// `duration_ticks`), and one removed.
    pub add: Ref,
    pub remove: Ref,
    pub duration_ticks: u32,
    /// A stimulus applied right away where it happened, within `radius` metres: a chain
    /// reaction (an explosion setting the next patch alight).
    pub emit: Ref,
    pub radius: f32,
    /// An event for the game, where it happened, with a magnitude.
    pub signal: Ref,
    pub magnitude: f32,
    /// Entity rules: no later rule for this stimulus is tried (1).
    pub stop: u32,
    /// Field rules on a material (1): the rule acts at once on everything connected to the cell
    /// it matched that holds the same material on the same layer and level: every cell of a
    /// puddle, every cell of a cloud, and a whole body of ground (a lake, [`crate::Flood`]) where it
    /// matched the ground's base. A current runs through all the water it touches.
    pub flood: u32,
}

impl Component for Rule {
    const NAME: &'static str = "reactions.Rule";
}

/// The longest anything lasts on the field, in ticks (18 minutes at 60 Hz): longer durations are
/// cut to it.
pub const MAX_DURATION: u32 = u16::MAX as u32;

/// The last ticks of the life of a timed material lasting `duration` ticks, over which it fades
/// out: drawn thinning, and a cloud past the first half of them hides nothing any more
/// ([`crate::Field::blocks_line`]).
pub fn fade_ticks(duration: u32) -> u32 {
    (duration / 6).clamp(30, 600)
}

/// The definitions as a world holds them, read once per system run: the settings, and the tables
/// as the world names them (shared, never copied).
#[derive(Clone, Debug, Default)]
pub struct Defs {
    pub settings: Settings,
    pub stimuli: Table<Stimulus>,
    pub materials: Table<Material>,
    pub statuses: Table<Status>,
    pub rules: Table<Rule>,
}

impl Defs {
    /// The definitions in `world` (empty if no rules were put into it).
    pub fn of(world: &World) -> Defs {
        Defs {
            settings: world.get::<Settings>(integra_kernel::EntityId::WORLD).copied().unwrap_or_default(),
            stimuli: world.table(),
            materials: world.table(),
            statuses: world.table(),
            rules: world.table(),
        }
    }

    /// `stimulus`, then its fallback, then that one's, ...
    pub fn chain(&self, stimulus: usize) -> Vec<usize> {
        let mut chain = vec![stimulus];
        while let Some(next) = self.stimuli.get(*chain.last().unwrap()).and_then(|s| s.fallback.get()) {
            if chain.contains(&next) || chain.len() > self.stimuli.len() {
                break; // a cycle an edit introduced: parsing refuses them
            }
            chain.push(next);
        }
        chain
    }

    /// How long a material lasts on the field by itself, in ticks (0: until changed).
    pub fn material_duration(&self, material: usize) -> u32 {
        self.materials.get(material).map_or(0, |m| m.duration_ticks).min(MAX_DURATION)
    }

    /// Whether a material is bare ground.
    pub fn is_bare(&self, material: usize) -> bool {
        self.materials.get(material).is_some_and(|m| m.bare != 0)
    }

    /// Tags of a material (0 for none or unknown).
    pub fn material_tags(&self, material: Option<usize>) -> u32 {
        material.and_then(|m| self.materials.get(m)).map_or(0, |m| m.tags)
    }
}

/// A material or status as its file describes it: its name, its definition and how it looks (any
/// JSON, for the game's presentation; the rules never read it).
#[derive(Clone, Debug)]
pub struct Named<T> {
    pub name: String,
    pub def: T,
    pub look: Value,
}

/// A parsed rule file: every definition with its name, ready to spawn into a world.
#[derive(Clone, Debug)]
pub struct Rules {
    pub name: String,
    pub settings: Settings,
    /// Tag names, in bit order.
    pub tags: Vec<String>,
    pub stimuli: Vec<Named<Stimulus>>,
    pub materials: Vec<Named<Material>>,
    pub statuses: Vec<Named<Status>>,
    /// Signal names, in the order rules first name them.
    pub signals: Vec<String>,
    pub rules: Vec<Rule>,
    /// The file's `"game"` object, as written: whatever else the game keeps with its rules.
    pub game: Value,
}

impl Rules {
    pub fn from_json(json: &str) -> Result<Rules, String> {
        let file: File = serde_json::from_str(json).map_err(|e| e.to_string())?;
        parse(file)
    }

    /// Tick 0: the settings resource and the four tables, in order (the order is the index
    /// everything refers to them by).
    pub fn spawn(&self, world: &mut World) {
        world.insert_resource(self.settings);
        // The field's clock, if the world has none yet (spawning again keeps its timers).
        if !world.has::<crate::Clock>(integra_kernel::EntityId::WORLD) {
            world.insert_resource(crate::Clock::default());
        }
        world.set_table(&self.stimuli.iter().map(|s| s.def).collect::<Vec<_>>());
        world.set_table(&self.materials.iter().map(|m| m.def).collect::<Vec<_>>());
        world.set_table(&self.statuses.iter().map(|s| s.def).collect::<Vec<_>>());
        world.set_table(&self.rules);
    }

    pub fn stimulus(&self, name: &str) -> Option<usize> {
        self.stimuli.iter().position(|s| s.name == name)
    }

    pub fn material(&self, name: &str) -> Option<usize> {
        self.materials.iter().position(|m| m.name == name)
    }

    pub fn status(&self, name: &str) -> Option<usize> {
        self.statuses.iter().position(|s| s.name == name)
    }

    pub fn signal(&self, name: &str) -> Option<usize> {
        self.signals.iter().position(|s| s == name)
    }

    /// The bit of the tag called `name` (0 if no such tag).
    pub fn tag(&self, name: &str) -> u32 {
        self.tags.iter().position(|t| t == name).map_or(0, |i| 1 << i)
    }

    /// The bits of the statuses called `names` (for immunity masks), or the first unknown name.
    pub fn status_mask(&self, names: &[String]) -> Result<u32, String> {
        names.iter().try_fold(0, |mask, name| {
            let index = self.status(name).ok_or_else(|| format!("no status `{name}`"))?;
            if index >= 32 {
                return Err(format!("status `{name}` is beyond the 32 an immunity mask holds"));
            }
            Ok(mask | 1 << index)
        })
    }
}

// ---- the file format --------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    cell: f32,
    cloud_height: f32,
    #[serde(default = "default_level_tolerance")]
    level_tolerance: f32,
    #[serde(default = "default_chain_limit")]
    chain_limit: u32,
    #[serde(default)]
    tags: Vec<String>,
    stimuli: Vec<StimulusFile>,
    materials: Vec<MaterialFile>,
    #[serde(default)]
    statuses: Vec<StatusFile>,
    #[serde(default)]
    field: Vec<RuleFile>,
    #[serde(default)]
    entities: Vec<RuleFile>,
    #[serde(default)]
    game: Value,
}

fn default_level_tolerance() -> f32 {
    0.75
}

fn default_chain_limit() -> u32 {
    96
}

fn one() -> f32 {
    1.0
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StimulusFile {
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    #[serde(default)]
    fallback: Option<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum LayerFile {
    Ground,
    Air,
}

impl LayerFile {
    fn bits(self) -> u32 {
        match self {
            LayerFile::Ground => layer::GROUND,
            LayerFile::Air => layer::AIR,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmitFile {
    stimulus: String,
    every_ticks: u32,
    #[serde(default = "one")]
    chance: f32,
    #[serde(default)]
    for_ticks: u32,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct EffectsFile {
    #[serde(default)]
    harm: f32,
    #[serde(default = "one")]
    move_scale: f32,
    #[serde(default = "one")]
    traction: f32,
}

impl Default for EffectsFile {
    fn default() -> Self {
        EffectsFile { harm: 0.0, move_scale: 1.0, traction: 1.0 }
    }
}

impl EffectsFile {
    fn effects(self, what: &str) -> Result<Effects, String> {
        if self.move_scale < 0.0 || self.traction < 0.0 || !(self.harm + self.move_scale + self.traction).is_finite() {
            return Err(format!("{what}: effects must be finite, scales not negative"));
        }
        Ok(Effects { harm: self.harm, move_scale: self.move_scale, traction: self.traction })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MaterialFile {
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    layer: LayerFile,
    #[serde(default)]
    duration_ticks: u32,
    #[serde(default)]
    decays_to: Option<String>,
    #[serde(default)]
    leaves: Option<String>,
    #[serde(default)]
    contact: Option<String>,
    #[serde(default)]
    emit: Option<EmitFile>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    effects: EffectsFile,
    #[serde(default)]
    bare: bool,
    #[serde(default)]
    look: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusFile {
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    #[serde(default)]
    duration_ticks: u32,
    #[serde(default)]
    emit: Option<EmitFile>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    effects: EffectsFile,
    #[serde(default)]
    look: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    when: String,
    #[serde(default)]
    on: Option<String>,
    #[serde(default)]
    layer: Option<LayerFile>,
    #[serde(default, rename = "become")]
    becomes: Option<String>,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    air: Option<String>,
    #[serde(default)]
    add: Option<String>,
    #[serde(default)]
    remove: Option<String>,
    #[serde(default)]
    duration_ticks: u32,
    #[serde(default)]
    emit: Option<String>,
    #[serde(default)]
    radius: f32,
    #[serde(default)]
    signal: Option<String>,
    #[serde(default = "one")]
    magnitude: f32,
    #[serde(default)]
    stop: bool,
    #[serde(default)]
    flood: bool,
}

const RESERVED: [&str; 2] = ["nothing", "anything"];

fn unique<'a>(names: impl Iterator<Item = &'a String>, what: &str) -> Result<(), String> {
    let mut seen: Vec<&String> = Vec::new();
    for name in names {
        if seen.contains(&name) {
            return Err(format!("{what} `{name}` is defined twice"));
        }
        if RESERVED.contains(&name.as_str()) {
            return Err(format!("`{name}` is a reserved word, not a {what} name"));
        }
        seen.push(name);
    }
    Ok(())
}

fn parse(file: File) -> Result<Rules, String> {
    if !(file.cell > 0.0 && file.cloud_height > 0.0 && file.level_tolerance > 0.0) {
        return Err("cell, cloud_height and level_tolerance must be positive".into());
    }
    if file.tags.len() > 32 {
        return Err(format!("{} tags; a tag is a bit, so at most 32", file.tags.len()));
    }
    if file.materials.len() > 255 || file.statuses.len() > 255 {
        return Err("at most 255 materials and 255 statuses".into());
    }
    unique(file.stimuli.iter().map(|s| &s.name), "stimulus")?;
    unique(file.materials.iter().map(|m| &m.name), "material")?;
    unique(file.statuses.iter().map(|s| &s.name), "status")?;
    unique(file.tags.iter(), "tag")?;

    let stimulus = |name: &str, what: &str| {
        file.stimuli.iter().position(|s| s.name == name).ok_or_else(|| format!("{what}: no stimulus `{name}`"))
    };
    let material = |name: &str, what: &str| {
        file.materials.iter().position(|m| m.name == name).ok_or_else(|| format!("{what}: no material `{name}`"))
    };
    let status = |name: &str, what: &str| {
        file.statuses.iter().position(|s| s.name == name).ok_or_else(|| format!("{what}: no status `{name}`"))
    };
    let tags = |names: &[String], what: &str| {
        names.iter().try_fold(0u32, |bits, name| {
            let i = file.tags.iter().position(|t| t == name).ok_or_else(|| {
                format!("{what}: unknown tag `{name}` (declare it in `tags`: {})", file.tags.join(", "))
            })?;
            Ok::<u32, String>(bits | 1 << i)
        })
    };
    let emit = |e: &Option<EmitFile>, what: &str| -> Result<(Ref, u32, f32, u32), String> {
        let Some(e) = e else { return Ok((Ref::NONE, 0, 0.0, 0)) };
        if e.every_ticks == 0 || !(0.0..=1.0).contains(&e.chance) {
            return Err(format!("{what}: `emit` needs every_ticks >= 1 and a chance in 0..1"));
        }
        Ok((Ref::to(stimulus(&e.stimulus, what)?), e.every_ticks, e.chance, e.for_ticks))
    };

    let mut stimuli = Vec::new();
    for s in &file.stimuli {
        let fallback = s.fallback.as_deref().map(|f| stimulus(f, &format!("stimulus `{}`", s.name))).transpose()?;
        stimuli.push(Named { name: s.name.clone(), def: Stimulus { fallback: fallback.into() }, look: Value::Null });
    }
    for (i, s) in stimuli.iter().enumerate() {
        let mut seen = vec![i];
        let mut next = s.def.fallback.get();
        while let Some(n) = next {
            if seen.contains(&n) {
                return Err(format!("stimulus `{}` falls back to itself", s.name));
            }
            seen.push(n);
            next = stimuli[n].def.fallback.get();
        }
    }

    let layer_of = |m: usize| file.materials[m].layer;
    let mut materials = Vec::new();
    for m in &file.materials {
        let what = format!("material `{}`", m.name);
        let decays_to = m.decays_to.as_deref().map(|d| material(d, &what)).transpose()?;
        if decays_to.is_some_and(|d| layer_of(d) != m.layer) {
            return Err(format!("{what}: decays to a material of another layer"));
        }
        let leaves = m.leaves.as_deref().map(|l| material(l, &what)).transpose()?;
        if leaves.is_some() && m.layer != LayerFile::Ground {
            return Err(format!("{what}: only ground materials leave a cloud"));
        }
        if leaves.is_some_and(|l| layer_of(l) != LayerFile::Air) {
            return Err(format!("{what}: `leaves` names a material that is not a cloud"));
        }
        let (emit, emit_every, emit_chance, emit_for) = emit(&m.emit, &what)?;
        if emit_for > 0 && m.duration_ticks == 0 {
            return Err(format!("{what}: `for_ticks` counts from when it appeared, so it needs a duration"));
        }
        if m.bare
            && (m.layer != LayerFile::Ground
                || m.duration_ticks > 0
                || decays_to.is_some()
                || leaves.is_some()
                || m.emit.is_some())
        {
            return Err(format!(
                "{what}: bare ground is what the ground is made of: on the ground layer, lasting, decaying to nothing, leaving nothing, emitting nothing"
            ));
        }
        let def = Material {
            layer: m.layer.bits(),
            duration_ticks: m.duration_ticks,
            decays_to: decays_to.into(),
            leaves: leaves.into(),
            contact: m.contact.as_deref().map(|c| stimulus(c, &what)).transpose()?.into(),
            emit,
            emit_every,
            emit_chance,
            emit_for,
            tags: tags(&m.tags, &what)?,
            effects: m.effects.effects(&what)?,
            bare: m.bare as u32,
        };
        materials.push(Named { name: m.name.clone(), def, look: m.look.clone() });
    }

    let bare = |m: usize| file.materials[m].bare;
    for m in &file.materials {
        let into_bare = [&m.decays_to, &m.leaves].into_iter().flatten().any(|n| material(n, "").is_ok_and(bare));
        if into_bare {
            return Err(format!("material `{}`: decays to or leaves bare ground, which no cell holds", m.name));
        }
    }

    let mut statuses = Vec::new();
    for s in &file.statuses {
        let what = format!("status `{}`", s.name);
        let (emit, emit_every, _, emit_for) = emit(&s.emit, &what)?;
        let def = Status {
            duration_ticks: s.duration_ticks,
            emit,
            emit_every,
            emit_for,
            tags: tags(&s.tags, &what)?,
            effects: s.effects.effects(&what)?,
        };
        statuses.push(Named { name: s.name.clone(), def, look: s.look.clone() });
    }

    let mut signals: Vec<String> = Vec::new();
    let mut rules = Vec::new();
    for (i, r) in file.field.iter().enumerate() {
        let what = format!("field rule {i} (`{}`)", r.when);
        if r.add.is_some() || r.remove.is_some() || r.stop {
            return Err(format!("{what}: `add`, `remove` and `stop` are for entity rules"));
        }
        let (on_kind, on, layer) = match r.on.as_deref() {
            None => {
                return Err(format!("{what}: field rules name what they act `on` (a material, nothing or anything)"));
            }
            Some("nothing") => (on::NOTHING, Ref::NONE, r.layer.unwrap_or(LayerFile::Ground)),
            Some("anything") => (on::ANYTHING, Ref::NONE, r.layer.unwrap_or(LayerFile::Ground)),
            Some(name) => {
                let m = material(name, &what)?;
                if r.layer.is_some_and(|l| l != layer_of(m)) {
                    return Err(format!("{what}: `{name}` is not on that layer"));
                }
                (on::ONE, Ref::to(m), layer_of(m))
            }
        };
        let becomes = r.becomes.as_deref().map(|b| material(b, &what)).transpose()?;
        if becomes.is_some_and(|b| layer_of(b) != layer) {
            return Err(format!("{what}: becomes a material of another layer"));
        }
        if becomes.is_some() && r.clear {
            return Err(format!("{what}: `become` and `clear` exclude each other"));
        }
        if becomes.is_some_and(bare) {
            return Err(format!("{what}: becomes bare ground, which no cell holds"));
        }
        if r.flood && on_kind != on::ONE {
            return Err(format!("{what}: `flood` runs through what holds the material it is `on`, so it names one"));
        }
        let air = r.air.as_deref().map(|a| material(a, &what)).transpose()?;
        if air.is_some() && layer != LayerFile::Ground {
            return Err(format!("{what}: `air` raises a cloud from a ground rule; air rules use `become`"));
        }
        if air.is_some_and(|a| layer_of(a) != LayerFile::Air) {
            return Err(format!("{what}: `air` names a material that is not a cloud"));
        }
        rules.push(Rule {
            when: stimulus(&r.when, &what)? as u32,
            scope: layer.bits(),
            on_kind,
            on,
            becomes: becomes.into(),
            clear: r.clear as u32,
            air: air.into(),
            add: Ref::NONE,
            remove: Ref::NONE,
            duration_ticks: r.duration_ticks,
            emit: r.emit.as_deref().map(|e| stimulus(e, &what)).transpose()?.into(),
            radius: r.radius.max(0.0),
            signal: signal_ref(&mut signals, r.signal.as_deref()),
            magnitude: r.magnitude,
            stop: 0,
            flood: r.flood as u32,
        });
    }
    for (i, r) in file.entities.iter().enumerate() {
        let what = format!("entity rule {i} (`{}`)", r.when);
        if r.becomes.is_some() || r.air.is_some() || r.clear || r.layer.is_some() || r.flood {
            return Err(format!("{what}: `become`, `air`, `clear`, `layer` and `flood` are for field rules"));
        }
        let (on_kind, on) = match r.on.as_deref() {
            None | Some("anything") => (on::ANYTHING, Ref::NONE),
            Some("nothing") => (on::NOTHING, Ref::NONE),
            Some(name) => (on::ONE, Ref::to(status(name, &what)?)),
        };
        rules.push(Rule {
            when: stimulus(&r.when, &what)? as u32,
            scope: scope::ENTITY,
            on_kind,
            on,
            becomes: Ref::NONE,
            clear: 0,
            air: Ref::NONE,
            add: r.add.as_deref().map(|a| status(a, &what)).transpose()?.into(),
            remove: r.remove.as_deref().map(|a| status(a, &what)).transpose()?.into(),
            duration_ticks: r.duration_ticks,
            emit: r.emit.as_deref().map(|e| stimulus(e, &what)).transpose()?.into(),
            radius: r.radius.max(0.0),
            signal: signal_ref(&mut signals, r.signal.as_deref()),
            magnitude: r.magnitude,
            stop: r.stop as u32,
            flood: 0,
        });
    }

    Ok(Rules {
        name: file.name,
        settings: Settings {
            cell: file.cell,
            cloud_height: file.cloud_height,
            level_tolerance: file.level_tolerance,
            chain_limit: file.chain_limit,
        },
        tags: file.tags,
        stimuli,
        materials,
        statuses,
        signals,
        rules,
        game: file.game,
    })
}

fn signal_ref(signals: &mut Vec<String>, name: Option<&str>) -> Ref {
    let Some(name) = name else { return Ref::NONE };
    let index = signals.iter().position(|s| s == name).unwrap_or_else(|| {
        signals.push(name.to_string());
        signals.len() - 1
    });
    Ref::to(index)
}
