//! A game's effects with every name resolved: textures to layers and books, ramps to rows,
//! sprites to kinds. Built once from the files ([`Library::parse`]): each effect file is worked
//! out as JSON ([`crate::expand`]: its params put in, the effects it uses laid into it), read as
//! the format ([`crate::format`]), and resolved here. Every error names the effect and the layer,
//! and says what was meant where a name is close to one there is.

use std::collections::BTreeMap;

use integra_render::{DecalKind, EffectSprite, Sprite, VfxBook, VfxMaterial, VfxShape, VfxVolumeShape};

use crate::color::{Gradient, Paint};
use crate::curve::{Curve, Range};
use crate::eval::Quality;
use crate::expand::{Param, layer_name, unknown};
use crate::format::*;
use crate::inputs::{Formula, Input, Value};

/// Where an effect is played from: its index in its library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectId(pub u32);

/// The files a library is made from, by name (a file's stem). Its effects are one namespace: an
/// effect made to be used by others (`"part": true`) is a file among them like any other.
#[derive(Default)]
pub struct Sources<'a> {
    pub textures: Vec<(&'a str, &'a [u8])>,
    pub ramps: &'a [u8],
    pub effects: Vec<(&'a str, &'a [u8])>,
    /// The debris pieces' descriptors (`data/vfx/debris/<name>.json`: `crate::debris::PieceFile`).
    pub debris: Vec<(&'a str, &'a [u8])>,
}

/// A texture of the library: where its layers start and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub name: String,
    /// What it is a picture of and what it is for, as its file says (`TextureFile::about`).
    pub about: String,
    /// Its first layer in the library's layer list.
    pub layer: u32,
    /// Its layer files, in order.
    pub files: Vec<String>,
    /// Its book's index, if it is a flipbook.
    pub book: Option<u32>,
    /// Whether a flipbook's frames carry the light of hot gas (`TextureFile::emissive`): what its
    /// emitters' `ramp` and `glow` draw.
    pub emissive: bool,
    pub fps: f32,
    /// How far into it a layer that plays it over its life opens it (`TextureFile::opens`).
    pub opens: f32,
    pub channels: Vec<String>,
}

#[derive(Clone)]
pub struct Library {
    pub textures: Vec<Texture>,
    pub books: Vec<VfxBook>,
    pub ramps: Vec<(String, [[f32; 4]; integra_render::VFX_RAMP_WIDTH])>,
    /// Each ramp's stops as its file writes them (position 0..1, linear light), in the order of
    /// `ramps`: what a tool lists, the rows above being what is drawn.
    pub ramp_stops: Vec<Vec<(f32, [f32; 3])>>,
    /// What each ramp is for, as its file says (nothing where it says nothing), in the order of
    /// `ramps`.
    pub ramp_about: Vec<String>,
    /// The pieces `debris` layers throw (`data/vfx/debris/`), by name.
    pub pieces: Vec<crate::debris::Piece>,
    /// Its effects by id: one taken out ([`Library::remove`]) leaves its place empty, for it alone.
    effects: Vec<Option<Effect>>,
    /// The id of every effect it ever held, by name: one added again comes back to its own.
    names: BTreeMap<String, EffectId>,
}

#[derive(Clone, Debug)]
pub struct Effect {
    pub name: String,
    /// What it is, as its file says.
    pub about: String,
    /// Seconds; infinite for one played as long as it is kept.
    pub duration: f32,
    /// The size it is authored at, metres (its file's `size`, 1 if none): a player scales an
    /// instance by the size it plays it for over this ([`Effect::scale_for`]).
    pub size: f32,
    /// Its layers, those of the effects it uses among them (named `<use>/<layer>`).
    pub layers: Vec<Layer>,
    /// Whether it is made to be used by other effects (its file's `part`).
    pub part: bool,
    /// Whether it is meant to hide whoever stands in it (its file's `hides`: a smoke grenade, a veil,
    /// what a body goes up in): `integra vfx preview` finds fault with any other that does.
    pub hides: bool,
    /// What a `use` of it may set, with its defaults.
    pub params: Vec<Param>,
    /// The effects it uses, each once (those they use among them).
    pub uses: Vec<String>,
    /// What its player may hand over as it plays (`crate::inputs`): its own and its parts', each
    /// once; a layer names one by its place among them.
    pub inputs: Vec<Input>,
    /// Its file worked out: its params put in and the effects it uses laid into it. What is read
    /// and played.
    pub flat: serde_json::Value,
    /// Its visual target, as its file says it (none of a part's it uses): what must command the
    /// picture when ([`Beat`]), what must still be seen at `low` ([`Seen`]), and the clip or picture
    /// it was matched against (a path, as written). What `integra vfx preview` holds it to.
    pub beats: Vec<Beat>,
    pub low: Vec<Seen>,
    pub reference: Option<String>,
}

/// One of an effect's beats (`BeatFile`), its names resolved to its layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Beat {
    /// As its file names it, else `beat <its place>`.
    pub name: String,
    /// What must dominate, by its places among the effect's layers, and as the file names it.
    pub lead: Vec<usize>,
    pub lead_names: Vec<String>,
    /// What it must dominate, likewise; every other layer where the file names none (`over_names`
    /// empty).
    pub over: Vec<usize>,
    pub over_names: Vec<String>,
    /// Its window, seconds (its end infinite only in an effect with no `duration` that set none).
    pub start: f32,
    pub end: f32,
    pub by: Measure,
}

/// Something an effect's file says must still be seen at `low` (its `low`): a layer, or every
/// layer a `use` brought, by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub name: String,
    pub layers: Vec<usize>,
}

impl Effect {
    /// The window its layers at `places` show over: from the first of their starts to the last any
    /// of them has anything left (a window's end, and the longest life of what an emitter or debris
    /// throws).
    pub fn shows(&self, places: &[usize]) -> (f32, f32) {
        let effect = self;
        let mut window = (f32::INFINITY, 0f32);
        for &index in places {
            let layer = &effect.layers[index];
            let lives = match &layer.what {
                What::Sprites(e) => e.life.most,
                What::Debris(d) => d.life.most,
                _ => 0.0,
            };
            window = (window.0.min(layer.start), window.1.max(layer.end.min(effect.duration) + lives));
        }
        window
    }
}

/// The places of the layers `name` names among `layers`: the layer of that name, or every layer
/// a `use` of that name brought (`<name>/...`).
pub fn named_layers(layers: &[Layer], name: &str) -> Vec<usize> {
    let names = |layer: &str| layer.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    layers.iter().enumerate().filter(|(_, l)| !name.is_empty() && names(&l.name)).map(|(index, _)| index).collect()
}

/// Every name a beat or `low` may give among `layers`: each layer's, and each `use` its name says
/// brought it (`a/b/c`: `a`, `a/b`, `a/b/c`), once each in order.
fn layer_names(layers: &[Layer]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for layer in layers {
        let mut at = 0;
        loop {
            let end = layer.name[at..].find('/').map_or(layer.name.len(), |k| at + k);
            let name = &layer.name[..end];
            if !name.is_empty() && !all.iter().any(|n| n == name) {
                all.push(name.to_string());
            }
            if end == layer.name.len() {
                break;
            }
            at = end + 1;
        }
    }
    all
}

/// An effect's `beats` and `low` as its file writes them, resolved against its `layers`.
fn target(file: &serde_json::Map<String, serde_json::Value>, layers: &[Layer], duration: f32) -> Result<(Vec<Beat>, Vec<Seen>), String> {
    let all = layer_names(layers);
    let places = |what: &str, names: &[String]| -> Result<Vec<usize>, String> {
        let mut places: Vec<usize> = Vec::new();
        for name in names {
            let found = named_layers(layers, name);
            if found.is_empty() {
                return Err(format!("`{what}`: {}", unknown("layer or `use`", name, all.iter().map(String::as_str))));
            }
            for place in found {
                if !places.contains(&place) {
                    places.push(place);
                }
            }
        }
        Ok(places)
    };
    let beats: Vec<BeatFile> = match file.get("beats") {
        None => Vec::new(),
        Some(beats) => serde_json::from_value(beats.clone()).map_err(|e| format!("`beats`: {}", crate::expand::said(&e.to_string(), &[])))?,
    };
    let mut out = Vec::new();
    for (index, beat) in beats.into_iter().enumerate() {
        let name = if beat.name.is_empty() { format!("beat {}", index + 1) } else { beat.name.clone() };
        let wrong = |e: String| format!("beat `{name}`: {e}");
        if beat.lead.is_empty() {
            return Err(wrong("its `lead` names nothing: the layers (or `use`s) that must dominate".into()));
        }
        let lead = places("lead", &beat.lead).map_err(wrong)?;
        let over = if beat.over.is_empty() {
            (0..layers.len()).filter(|p| !lead.contains(p)).collect()
        } else {
            places("over", &beat.over).map_err(wrong)?
        };
        if let Some(both) = over.iter().find(|p| lead.contains(p)) {
            return Err(wrong(format!("layer `{}` is both in its `lead` and `over` it", layers[*both].name)));
        }
        let end = beat.end.unwrap_or(duration);
        if beat.start >= duration {
            return Err(wrong(format!("it starts at {} s, when the effect ({duration} s) has ended", beat.start)));
        }
        if beat.start < 0.0 || !(end > beat.start) {
            return Err(wrong(format!("its window ({}..{end}) is empty", beat.start)));
        }
        out.push(Beat { name, lead, lead_names: beat.lead, over, over_names: beat.over, start: beat.start, end, by: beat.by });
    }
    let low: Vec<String> = match file.get("low") {
        None => Vec::new(),
        Some(low) => serde_json::from_value(low.clone()).map_err(|e| format!("`low` is a list of layers' or `use`s' names: {e}"))?,
    };
    let low = low
        .into_iter()
        .map(|name| Ok(Seen { layers: places("low", std::slice::from_ref(&name))?, name }))
        .collect::<Result<Vec<_>, String>>()?;
    Ok((out, low))
}

impl Effect {
    /// Whether any of its layers is simulated (`crate::sim`).
    pub fn simulates(&self) -> bool {
        self.layers.iter().any(|l| matches!(&l.what, What::Sprites(e) if e.sim.is_some()))
    }

    /// Whether any of its emitters spawns on the body it plays on (`"shape": { "body": ... }`):
    /// whoever plays it then hands that body over (`Instance::body`).
    pub fn on_body(&self) -> bool {
        self.layers.iter().any(|l| matches!(&l.what, What::Sprites(e) if e.body.is_some()))
    }

    /// The scale an instance played for something `size` metres big is drawn at (its authored
    /// [`Effect::size`] to that).
    pub fn scale_for(&self, size: f32) -> f32 {
        (size / self.size).max(0.0)
    }

    /// Whether it trails behind a moving origin (a projectile's flight): a ribbon along where
    /// the origin was, or an emitter spawning as it travels or carrying its velocity.
    pub fn trails(&self) -> bool {
        self.layers.iter().any(|l| match &l.what {
            What::Ribbon(r) => !r.source.spans(),
            // (An emitter only events spawn inherits its parent particle's velocity, not the origin's.)
            What::Sprites(e) => e.per_metre > 0.0 || (e.inherit > 0.0 && (e.burst > 0 || e.rate > 0.0)),
            _ => false,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub role: Roles,
    pub start: f32,
    pub end: f32,
    /// Seconds its window's curves run over, again and again (`LayerFile::period`).
    pub period: Option<f32>,
    /// Metres in the effect's frame (an instance's scale sizes it; the layer's own does not).
    pub offset: [f32; 3],
    /// Its size and its brightness, multiples (`LayerFile::scale`, `LayerFile::intensity`).
    pub scale: f32,
    pub intensity: f32,
    /// Drawn at this quality and finer; only at qualities coarser than this.
    pub at_least: Option<Quality>,
    pub below: Option<Quality>,
    /// Drawn only where the renderer does not draw this.
    pub without: Option<Without>,
    /// What of it its effect's number inputs change as it plays (none: nothing).
    pub driven: Option<Box<Driven>>,
    pub what: What,
}

/// A layer's `intensity` and `scale` as formulas over its effect's number inputs, each times
/// its fixed one (`LayerFile::intensity_by`, `LayerFile::scale_by`).
#[derive(Clone, Debug, Default)]
pub struct Driven {
    pub intensity: Option<Formula>,
    pub scale: Option<Formula>,
}

impl Layer {
    /// Whether `quality` draws it at all, by its `at_least` and `below`.
    pub fn at(&self, quality: Quality) -> bool {
        self.at_least.is_none_or(|q| quality >= q) && self.below.is_none_or(|q| quality < q)
    }
}

#[derive(Clone, Debug)]
pub enum What {
    Sprites(Box<Emitter>),
    Ribbon(Box<Ribbon>),
    Mesh(Box<MeshLayer>),
    Light(LightLayer),
    Fog(FogLayer),
    Volume(Box<VolumeLayer>),
    Debris(Box<crate::debris::DebrisLayer>),
    Decal(Box<DecalLayer>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// A flipbook; `liquid`: water (`VfxBook::liquid`), drawn with its own refraction.
    Book { book: u32, frames: u32, looped: bool, ramp: u32, liquid: bool },
    Particle(Sprite),
    Effect(EffectSprite),
    /// Nothing of its own: its trail alone (`"sprite": "none"`).
    Trail,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frames {
    /// Over a particle's life, a film from this far into it (0..1: `Texture::opens`).
    Life(f32),
    Rate(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeKind {
    Point,
    Sphere,
    Disc,
    Ring,
    Cone,
    Line,
    /// Through a box of `Emitter::size` in the effect's frame (a floor, a sheet).
    Box,
    /// Along where the effect's origin was over the last `Emitter::length` seconds.
    Path,
    /// On the body the effect plays on (`Emitter::body` says where on it).
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Outward,
    Random,
    Frame([f32; 3]),
    /// Off the surface an event spawned it from (`crate::sim`); the effect's up otherwise.
    Normal,
}

/// An emitter, resolved: angles in radians.
#[derive(Clone, Debug)]
pub struct Emitter {
    pub look: Look,
    pub burst: u32,
    /// Spawns a second, times its formula's value where its file writes one (`rate_by`).
    pub rate: f32,
    pub rate_by: Option<Formula>,
    pub per_metre: f32,
    pub most: u32,
    pub life: Range,
    pub shape: ShapeKind,
    pub radius: f32,
    pub angle: f32,
    pub length: f32,
    /// A box's size (`ShapeFile::size`).
    pub size3: [f32; 3],
    pub surface: bool,
    /// A sphere's burst laid evenly over it (`ShapeFile::even`).
    pub even: bool,
    pub speed: Range,
    pub direction: Direction,
    pub spread: f32,
    pub inherit: f32,
    pub gravity: [f32; 3],
    pub drag: f32,
    /// The share of the instance's wind the air it is in moves with (`EmitterFile::wind`).
    pub wind: f32,
    pub turbulence: [f32; 2],
    /// `EmitterFile::curl`: strength (m/s), scale (m), evolve (a second).
    pub curl: [f32; 3],
    pub orbit: f32,
    pub attract: f32,
    pub size: Curve,
    pub size_random: Range,
    pub alpha: Curve,
    pub color: Gradient,
    pub glow: Curve,
    pub erosion: Curve,
    pub frames: Frames,
    pub lit: f32,
    pub soft: Option<f32>,
    pub flat: bool,
    pub spin: Range,
    pub spin_rate: Range,
    pub stretch: f32,
    pub param: Option<f32>,
    /// Whether what it spawned goes when the effect is let go (`EmitterFile::held`).
    pub held: bool,
    /// Whether its particles ride with the effect's origin (`EmitterFile::attached`).
    pub attached: bool,
    /// A distortion's strength (`EmitterFile::distort`).
    pub distort: Option<f32>,
    /// A ribbon along each particle's own path (`EmitterFile::trail`).
    pub trail: Option<Trail>,
    /// Where on the body it spawns, with a `Body` shape (`crate::body`).
    pub body: Option<crate::body::BodyShape>,
    /// Its simulation (`EmitterFile::simulate`), where the renderer simulates.
    pub sim: Option<Box<crate::sim::Sim>>,
}

impl Emitter {
    /// How much of a particle is eaten away at `u` of its life: no more than the whole of it, which
    /// is gone (past it the renderer's threshold turns round, and shows it again).
    pub(crate) fn eaten(&self, u: f32) -> f32 {
        self.erosion.at(u).clamp(0.0, 1.0)
    }
}

/// A particle's trail (`TrailFile`).
#[derive(Clone, Debug)]
pub struct Trail {
    pub length: f32,
    pub segments: u32,
    pub width: Curve,
    pub alpha: Curve,
    pub color: Paint,
    pub u_scale: f32,
    pub material: VfxMaterial,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RibbonSource {
    Path,
    Wave,
    Helix,
    Line,
    Arc,
}

/// How broken a `band` is where it does not say.
const BROKEN: f32 = 0.6;

impl RibbonSource {
    /// Whether it runs from the origin to somewhere (a line, an arc) rather than along where the
    /// origin was.
    pub fn spans(self) -> bool {
        matches!(self, RibbonSource::Line | RibbonSource::Arc)
    }
}

#[derive(Clone, Debug)]
pub struct Ribbon {
    pub source: RibbonSource,
    pub length: f32,
    pub segments: u32,
    pub amplitude: f32,
    /// A wave's up-and-down reach, metres (`RibbonFile::rise`).
    pub rise: f32,
    pub wavelength: f32,
    pub speed: f32,
    pub phase: f32,
    pub branches: u32,
    pub to: Option<[f32; 3]>,
    pub width: Curve,
    pub alpha: Curve,
    pub fade: Curve,
    pub color: Paint,
    pub u_scale: f32,
    pub flat: bool,
    /// How many strokes of an arc there are (0: as many as its window holds).
    pub strikes: u32,
    /// What it shows: an arc's glow.
    pub material: VfxMaterial,
    /// What an arc's channel is drawn with (None: a glow alone), and how wide it is, a share of its
    /// `width`.
    pub channel: Option<VfxMaterial>,
    pub core: f32,
    /// The light an arc throws: how bright at 1 m, how far (metres).
    pub light: Option<[f32; 2]>,
}

/// An arc drawn as nothing is said of it: its channel's share of its width, how bright its glow and
/// its channel are, and how tightly the glow falls off from the channel.
const ARC_CORE: f32 = 0.05;
const ARC_GLOW: f32 = 0.75;
const ARC_HEAT: f32 = 7.0;
const ARC_TIGHT: f32 = 45.0;

#[derive(Clone, Debug)]
pub struct MeshLayer {
    pub shape: VfxShape,
    pub params: [f32; 4],
    pub scale: Curve,
    pub dimensions: [f32; 3],
    /// Radians.
    pub rotation: [f32; 3],
    /// Radians a second.
    pub spin: f32,
    pub upright: bool,
    pub color: Paint,
    pub alpha: Curve,
    pub reveal: [Curve; 2],
    pub material: VfxMaterial,
}

#[derive(Clone, Debug)]
pub struct FogLayer {
    pub radius: Curve,
    pub density: Curve,
    pub albedo: [f32; 3],
    pub emission: [f32; 3],
    pub glow: Curve,
    pub noise: f32,
}

#[derive(Clone, Debug)]
pub struct LightLayer {
    pub color: Paint,
    pub intensity: Curve,
    pub radius: Curve,
    pub flicker: f32,
}

/// A volume (`VolumeFile`), resolved: angles in radians.
#[derive(Clone, Debug)]
pub struct VolumeLayer {
    pub shape: VfxVolumeShape,
    /// A cone: a column laid along the effect's forward from its apex at the layer's offset.
    pub cone: bool,
    pub dimensions: [f32; 3],
    /// The shape's own share (`VolumeFile::taper`, its default put in).
    pub taper: f32,
    pub scale: Curve,
    pub rotation: [f32; 3],
    pub upright: bool,
    pub density: Curve,
    pub albedo: [f32; 3],
    pub ramp: u32,
    pub glow: Curve,
    pub heat: Curve,
    /// How many billows across its radius, their kind, how warped.
    pub noise: [f32; 3],
    pub erosion: Curve,
    pub flow: [f32; 3],
    pub swirl: f32,
    pub edge: f32,
    pub hollow: Curve,
    /// `VolumeFile`'s `cool`, `thin`, `ragged` and `core`: `integra_render::VfxVolume::form`.
    pub form: [Curve; 4],
}

/// A decal (`DecalFile`), resolved: its rotation in radians.
#[derive(Clone, Debug)]
pub struct DecalLayer {
    pub kind: DecalKind,
    pub radius: Curve,
    pub opacity: Curve,
    pub color: [f32; 3],
    pub glow: Curve,
    pub glow_color: [f32; 3],
    pub rotation: Range,
    pub depth: Option<f32>,
    pub ground: f32,
    pub reach: f32,
}

impl DecalLayer {
    /// Whether it gives off light: a scorch's or fissures' glow (frost, a wet patch and a splatter have none).
    pub fn glows(&self) -> bool {
        matches!(self.kind, DecalKind::Scorch | DecalKind::Fissures) && self.glow.most() > 0.0
    }
}

/// The colour inputs among `inputs`, or an error naming `name` if it is not one of them.
fn colour_input(name: &str, inputs: &[Input]) -> Result<(), String> {
    match inputs.iter().find(|i| i.name == name) {
        Some(Input { default: Value::Color(_), .. }) => Ok(()),
        Some(_) => Err(format!("`${name}` is a number input: a colour names a colour input")),
        None => {
            let colours = inputs.iter().filter(|i| matches!(i.default, Value::Color(_))).map(|i| i.name.as_str());
            Err(unknown("colour input", name, colours))
        }
    }
}

/// `p` with the input it names put as its place among the effect's `inputs`.
fn paint(p: &crate::color::PaintFile, inputs: &[Input]) -> Result<Paint, String> {
    if let Some(name) = &p.input {
        colour_input(name, inputs)?;
    }
    p.resolve(&inputs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>())
}

/// `g` with the inputs its colours name put as their places among the effect's `inputs`.
fn gradient(g: Gradient, inputs: &[Input]) -> Result<Gradient, String> {
    for name in g.inputs() {
        colour_input(name, inputs)?;
    }
    g.resolve(&inputs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>())
}

/// The marks a decal layer may leave (its `mark`), each with the colour it has where the layer
/// writes none.
pub const MARKS: [(Named, DecalKind, [f32; 3]); 5] = [
    (
        ("scorch", "the ground charred black at its heart through browning soot to a ragged rim, streaked outward, flecked with ash; with `glow`, embers in the cracks of its char that go out from the rim inwards as the glow falls. `color`: the char's"),
        DecalKind::Scorch,
        [0.018, 0.015, 0.013],
    ),
    (
        ("fissures", "the ground cracked open: jagged cracks out from its middle, forking, the ground between them heaved; with `glow`, light down the cracks (molten, charged), drawing in to the middle as it falls. `color`: what the cracks' walls darken to"),
        DecalKind::Fissures,
        [0.05, 0.045, 0.04],
    ),
    (("frost", "rime over the ground, pale and crystalline, feathered at its rim, glossier towards its middle. `color`: the ice's"), DecalKind::Frost, [0.78, 0.86, 0.95]),
    (("wet", "the ground soaked: darker and glossy, damp blotches at its rim, standing water at its heart. `color`: what it darkens the ground to"), DecalKind::Wet, [0.42, 0.4, 0.38]),
    (
        ("splatter", "a thick liquid flung down: a lopsided wet pool with fingers thrown out of it, heavy drops and a finer spray round it, drawn out along the way they flew. `color`: the liquid's where it stands thick"),
        DecalKind::Splatter,
        [0.05, 0.003, 0.003],
    ),
];

/// A name a file may write and what it stands for: the lists below are what the format reads
/// (an unknown name is held against them) and what a tool lists for an author
/// (`integra vfx catalog`).
pub type Named = (&'static str, &'static str);

/// The names of `list`.
pub fn names(list: &'static [Named]) -> impl Iterator<Item = &'static str> + Clone {
    list.iter().map(|named| named.0)
}

/// The procedural sprites an emitter may show (its `sprite`).
pub const SPRITES: [Named; 15] = [
    ("glow", "a soft round glow with a white-hot core: flashes, embers, light with no shape. `param`: its core's size"),
    ("puff", "a billowing soft-edged puff, lit by the scene: smoke, steam, dust. `param`: how ragged (0 round and full, 1 breaking into wisps)"),
    ("spark", "a hard bright point, drawn out along its flight with `stretch`: sparks, hot debris"),
    ("ring", "a thin soft ring facing the eye: a shockwave. `param`: its thickness as a share of its radius"),
    ("drop", "a small glossy bead of liquid lit by the scene: spray, spatter (with `glow`: molten)"),
    ("ripple", "a ripple spreading over water, lying flat: crests that bend the water's reflection. `param`: how far its train has spread"),
    ("flame", "a tongue of fire from its root along its flight: white-hot at the core, orange to dark red tips breaking into wisps as it ages"),
    ("smoke", "a puff of smoke or vapour lit by the sun, the sky and the lights near it"),
    ("ember", "a hot streak drawn back along its flight"),
    ("blaze", "a roiling billow of flame that hides what is behind it, cooling to sooty smoke as it ages: a fireball's body without a flipbook"),
    ("bolt", "a whole lightning bolt along its flight, tens of metres: a jagged branching core in a blue-violet glow"),
    ("arc", "a short jumping arc of lightning along its flight: a jagged white core in a coloured glow"),
    ("bubble", "a bubble that swells and bursts over its life"),
    ("shard", "a splinter of ice: a sharp, faceted, glinting crystal"),
    ("none", "nothing of its own: only its `trail` is drawn"),
];

/// Where an emitter's particles are born (its `shape.kind`).
pub const EMITTER_SHAPES: [Named; 8] = [
    ("point", "all at the layer's place; `outward` is any way"),
    ("sphere", "through a ball of `radius` (`surface`: on its skin)"),
    ("disc", "over a disc of `radius` lying flat, facing up (`surface`: on its rim)"),
    ("ring", "on a circle of `radius` lying flat"),
    ("cone", "all at the layer's place (its apex); `outward` is within `angle` degrees of the effect's forward"),
    ("line", "along `length` metres of the effect's forward; `outward` is any way"),
    ("box", "through a box of `size` ([across, up, along] the effect's frame, metres; `surface`: on its faces) centred on the layer's place: flat, a floor; thin, a sheet. `outward` is away from its middle"),
    ("path", "along where the effect's origin was over the last `length` seconds (where it is now, if it has not moved): a trail laid at once. `outward` is any way. Expanded on the CPU"),
];

/// The ways an emitter's particles may set off (its `velocity.direction`); or `[x, y, z]` in the
/// effect's frame (x right, y up, z forward).
pub const DIRECTIONS: [Named; 7] = [
    ("outward", "away from the middle of the emitter's shape (the default)"),
    ("random", "any way"),
    ("up", "the effect's up (+y)"),
    ("down", "the effect's down (-y)"),
    ("forward", "the way the effect faces or flies (+z)"),
    ("back", "against the way it faces (-z)"),
    ("normal", "off the surface an event spawned it from (`simulate`: a splash off the ground); up otherwise"),
];

/// What a ribbon runs along (its `source`).
pub const RIBBON_SOURCES: [Named; 5] = [
    ("path", "where the effect's origin was over the last `length` seconds: a projectile's trail"),
    ("wave", "that path swaying side to side (`amplitude`, `wavelength`, `speed`) and rising and dipping (`rise`): a serpent"),
    ("helix", "that path coiled round (`amplitude`, `wavelength`, `speed`)"),
    ("line", "straight from the layer's place to the target (or `to`, or `length` metres along forward): a beam"),
    ("arc", "to the target as lightning goes: jagged (`amplitude`, `wavelength`), struck `speed` times a second (`strikes` in all, then its afterimage), with `branches` forks: a white-hot channel (`core`, `heat`) in a glow as wide as its `width`; it takes no material"),
];

/// A mesh layer's shapes (its `shape`), each with the four numbers its `params` are when the
/// layer gives none. All are of radius 1 before the layer's `dimensions`; u and v are what its
/// material scrolls and tiles along.
pub const MESH_SHAPES: [(Named, VfxShape, [f32; 4]); 7] = [
    (("sphere", "a sphere: u round it, v from its top to its bottom. No params"), VfxShape::Sphere, [0.0; 4]),
    (
        ("tube", "an open tube up y from 0 to 1: u round it, v up it. params: [its top's radius (0: a cone), turns it is twisted from foot to top]"),
        VfxShape::Tube,
        [1.0, 0.0, 0.0, 0.0],
    ),
    (
        ("band", "a flat ring or arc round y: u round it, v across it. params: [the share of a turn it spans (1: whole), its inner radius, the angle it starts at (radians)]. `broken` unless it says not"),
        VfxShape::Band,
        [1.0, 0.8, 0.0, 0.0],
    ),
    (("dome", "the upper half of a sphere: u round it, v from its top to its rim. No params"), VfxShape::Dome, [0.0; 4]),
    (
        ("spiral", "a band winding up y from 0 to 1: v across it. params: [turns, its top's radius, the band's height as a share of the climb]"),
        VfxShape::Spiral,
        [2.0, 0.4, 0.2, 0.0],
    ),
    (("disc", "a disc lying flat (in xz): u round it, v out from its centre. No params"), VfxShape::Disc, [0.0; 4]),
    (
        ("crescent", "a crescent lying flat, thickest at its middle and pointed at its ends (a slash's sweep): u along it, v across it. params: [the share of a turn it spans, its inner radius, the angle it starts at (radians)]"),
        VfxShape::Crescent,
        [0.4, 0.6, 0.0, 0.0],
    ),
];

/// A volume layer's shapes (its `shape`), each filling the box its `dimensions` (half extents)
/// make, with what its `taper` is.
pub const VOLUME_SHAPES: [Named; 4] = [
    ("ball", "thickest at its heart, thinning to its skin: a burst, an orb, a puff. No `taper`"),
    ("column", "a pillar along its own y, thickest along its axis. `taper`: its top's radius as a share of its foot's (default 1: straight)"),
    ("cone", "a breath: its apex at the layer's `offset`, opening along the effect's forward; `dimensions` are its far end's radius across, its far end's radius up, its length. `taper`: its apex's radius as a share of its far end's (default 0.15)"),
    ("ring", "a torus lying flat: a shockwave's dust, a ring of flame. `taper`: its tube's thickness as a share of its radius (default 0.25)"),
];

impl Library {
    /// Every file read and every name resolved; the first thing wrong is the error (a library that
    /// does not read whole is a broken build).
    pub fn parse(sources: &Sources) -> Result<Library, String> {
        let (library, errors) = Library::parse_all(sources);
        match errors.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(library),
        }
    }

    /// Every file read and every name resolved, for a tool: everything wrong is listed, and the
    /// library is of what could be read (an effect that failed is left out).
    pub fn parse_all(sources: &Sources) -> (Library, Vec<String>) {
        let mut errors = Vec::new();
        let mut textures = Vec::new();
        let mut books = Vec::new();
        let mut layer = 0u32;
        let mut sorted: Vec<_> = sources.textures.clone();
        sorted.sort_by_key(|(name, _)| *name);
        for (name, bytes) in sorted {
            match Library::texture_file(name, bytes, layer, &mut books) {
                Ok(texture) => {
                    layer += texture.files.len() as u32;
                    textures.push(texture);
                }
                Err(e) => errors.push(format!("vfx texture `{name}`: {e}")),
            }
        }
        let ramps = match serde_json::from_slice::<RampsFile>(sources.ramps) {
            Ok(file) => file
                .into_iter()
                .map(|(name, ramp)| (name, ramp.about, ramp.stops.into_iter().map(|(at, colour)| (at, colour.0)).collect::<Vec<(f32, [f32; 3])>>()))
                .collect(),
            Err(e) => {
                errors.push(format!("vfx ramps: {e}"));
                Vec::new()
            }
        };
        let ramp_about = ramps.iter().map(|(_, about, _)| about.clone()).collect();
        let (ramps, ramp_stops) =
            ramps.into_iter().map(|(name, _, stops)| ((name, integra_render::vfx_ramp(&stops)), stops)).unzip();
        let mut pieces: Vec<crate::debris::Piece> = Vec::new();
        let mut sorted: Vec<_> = sources.debris.clone();
        sorted.sort_by_key(|(name, _)| *name);
        for (name, bytes) in sorted {
            match crate::debris::Piece::read(name, bytes) {
                Ok(piece) => pieces.push(piece),
                Err(e) => errors.push(format!("vfx debris `{name}`: {e}")),
            }
        }
        let mut library = Library {
            textures,
            books,
            ramps,
            ramp_stops,
            ramp_about,
            pieces,
            effects: Vec::new(),
            names: BTreeMap::new(),
        };
        let mut files = BTreeMap::new();
        for (name, bytes) in &sources.effects {
            match serde_json::from_slice::<serde_json::Value>(bytes) {
                Ok(file) => {
                    files.insert(*name, file);
                }
                Err(e) => errors.push(format!("vfx effect `{name}`: {e}")),
            }
        }
        for name in files.keys() {
            let effect = crate::expand::expand(name, &files).and_then(|expanded| library.resolve(name, expanded));
            match effect {
                Ok(effect) => {
                    library.names.insert(name.to_string(), EffectId(library.effects.len() as u32));
                    library.effects.push(Some(effect));
                }
                Err(e) => errors.push(format!("vfx effect `{name}`: {e}")),
            }
        }
        (library, errors)
    }

    fn texture_file(name: &str, bytes: &[u8], layer: u32, books: &mut Vec<VfxBook>) -> Result<Texture, String> {
        let file: TextureFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let book = match file.kind.as_str() {
            "flipbook" | "liquid" => {
                if file.layers.len() != 2 || file.frames == 0 || file.frames > file.cols * file.rows {
                    return Err("a flipbook is two layers of cols × rows frames".into());
                }
                if !(0.0..1.0).contains(&file.opens) || (file.looped && file.opens > 0.0) {
                    return Err("a film `opens` somewhere in 0..1 of itself, a loop at its start".into());
                }
                if books.len() >= integra_render::MAX_VFX_BOOKS {
                    return Err(format!("more than {} vfx flipbooks", integra_render::MAX_VFX_BOOKS));
                }
                books.push(VfxBook {
                    layer,
                    cols: file.cols,
                    rows: file.rows,
                    frames: file.frames,
                    motion_scale: file.motion_scale,
                    pivot: file.pivot,
                    looped: file.looped,
                    liquid: file.kind == "liquid",
                    one_way: file.one_way,
                });
                Some(books.len() as u32 - 1)
            }
            "mask" => None,
            other => return Err(unknown("kind", other, ["flipbook", "liquid", "mask"])),
        };
        // Water gives off no light of its own: a ramp and a glow draw nothing on it.
        let emissive = file.emissive && file.kind != "liquid";
        Ok(Texture { name: name.to_string(), about: file.about, layer, files: file.layers, book, emissive, fps: file.fps, opens: file.opens, channels: file.channels })
    }

    /// The effect named `name`, if the library holds it.
    pub fn id(&self, name: &str) -> Option<EffectId> {
        self.names.get(name).copied().filter(|&id| self.get(id).is_some())
    }

    /// The texture flipbook `book` (its index among the books) is.
    pub fn book(&self, book: u32) -> Option<&Texture> {
        self.textures.iter().find(|t| t.book == Some(book))
    }

    /// Effect `id`. Panics if the library does not hold it ([`Library::get`]).
    pub fn effect(&self, id: EffectId) -> &Effect {
        self.get(id).unwrap_or_else(|| panic!("the library holds no effect {}", id.0))
    }

    /// Effect `id`, if the library holds it (one taken out, [`Library::remove`], it does not).
    pub fn get(&self, id: EffectId) -> Option<&Effect> {
        self.effects.get(id.0 as usize)?.as_ref()
    }

    /// Every effect it holds, by id.
    pub fn effects(&self) -> impl Iterator<Item = (EffectId, &Effect)> + '_ {
        self.effects.iter().enumerate().filter_map(|(id, effect)| Some((EffectId(id as u32), effect.as_ref()?)))
    }

    /// Effect `name` worked out from `files` (its own file and those of every effect it uses, by
    /// name, as JSON: [`crate::expand`]) and resolved against the library's textures, ramps and
    /// pieces, as [`Library::parse`] reads each effect, and held from now on: what a client that
    /// fetches effect files as they are wanted adds as each one's files have come. Its id is the
    /// one it had if the library held it before (an id is only ever its own), else the next.
    /// Already held, it is not read again. The first thing wrong is the error.
    pub fn add(&mut self, name: &str, files: &BTreeMap<&str, serde_json::Value>) -> Result<EffectId, String> {
        if let Some(id) = self.id(name) {
            return Ok(id);
        }
        let effect = crate::expand::expand(name, files)
            .and_then(|expanded| self.resolve(name, expanded))
            .map_err(|e| format!("vfx effect `{name}`: {e}"))?;
        let next = EffectId(self.effects.len() as u32);
        let id = *self.names.entry(name.to_string()).or_insert(next);
        if id == next {
            self.effects.push(None);
        }
        self.effects[id.0 as usize] = Some(effect);
        Ok(id)
    }

    /// A copy of effect `id` held as `name`, its layers at the places in `muted` never drawn, all
    /// else as it was: each layer keeps its place, so what each spawns, its randomness and its
    /// simulation are the original's. What a tool draws to see what those layers account for in a
    /// picture (`integra vfx preview`'s beats). One held under `name` already is replaced.
    pub fn muted(&mut self, id: EffectId, name: &str, muted: &[usize]) -> EffectId {
        let mut copy = self.effect(id).clone();
        copy.name = name.to_string();
        for &index in muted {
            if let Some(layer) = copy.layers.get_mut(index) {
                // Drawn only below the lowest quality: never.
                (layer.at_least, layer.below) = (None, Some(Quality::Low));
            }
        }
        let next = EffectId(self.effects.len() as u32);
        let id = *self.names.entry(name.to_string()).or_insert(next);
        if id == next {
            self.effects.push(None);
        }
        self.effects[id.0 as usize] = Some(copy);
        id
    }

    /// Effect `id` taken out: the library no longer holds it ([`Library::get`]), and its id is
    /// given to no other (added again, it comes back to it).
    pub fn remove(&mut self, id: EffectId) {
        if let Some(effect) = self.effects.get_mut(id.0 as usize) {
            *effect = None;
        }
    }

    /// The layer files of every texture, in layer order.
    pub fn layer_files(&self) -> Vec<&str> {
        self.textures.iter().flat_map(|t| t.files.iter().map(String::as_str)).collect()
    }

    /// The piece named `name`: its place among the library's pieces.
    pub fn piece(&self, name: &str) -> Result<usize, String> {
        self.pieces
            .iter()
            .position(|p| p.name == name)
            .ok_or_else(|| unknown("debris piece", name, self.pieces.iter().map(|p| p.name.as_str())))
    }

    pub fn ramp(&self, name: &str) -> Result<u32, String> {
        self.ramps
            .iter()
            .position(|(n, _)| n == name)
            .map(|i| i as u32)
            .ok_or_else(|| unknown("ramp", name, self.ramps.iter().map(|r| r.0.as_str())))
    }

    fn texture(&self, name: &str) -> Result<&Texture, String> {
        self.textures
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| unknown("vfx texture", name, self.textures.iter().map(|t| t.name.as_str())))
    }

    fn channel(texture: &Texture, channel: &Option<serde_json::Value>) -> Result<u32, String> {
        match channel {
            None => Ok(0),
            Some(serde_json::Value::Number(n)) => {
                n.as_u64().filter(|c| *c < 4).map(|c| c as u32).ok_or_else(|| format!("channel {n}: 0..3"))
            }
            Some(serde_json::Value::String(s)) => texture.channels.iter().position(|c| c == s).map(|c| c as u32).ok_or_else(|| {
                unknown(&format!("channel of texture `{}`", texture.name), s, texture.channels.iter().map(String::as_str))
            }),
            Some(other) => Err(format!("channel {other}: a name or 0..3")),
        }
    }

    /// `m` resolved; a distortion of strength `distort` when it is one.
    fn material(&self, m: &MaterialFile, distort: Option<f32>) -> Result<VfxMaterial, String> {
        let main = self.texture(&m.texture)?;
        if main.book.is_some() {
            return Err(format!("`{}` is a flipbook: a material shows a mask's channel", m.texture));
        }
        let channel = Library::channel(main, &m.channel)?;
        let ramp = match (&m.ramp, distort) {
            (Some(ramp), _) => self.ramp(ramp)?,
            (None, Some(_)) => 0,
            (None, None) => return Err("its material has no `ramp` (only a distortion's may leave it out)".into()),
        };
        let mut material = VfxMaterial::new(main.layer, channel, ramp, m.intensity)
            .scrolling(m.scroll[0], m.scroll[1])
            .tiled(m.tiling[0], m.tiling[1])
            .with_opacity(m.opacity)
            .with_erosion(m.erosion)
            .with_shape(m.edge, m.fade, m.rim);
        if let Some(d) = &m.distort {
            let second = self.texture(&d.texture)?;
            let c = Library::channel(second, &d.channel)?;
            material = material.with_second(second.layer, c, d.scroll[0], d.scroll[1], d.strength, d.erode);
        }
        if m.one_sided {
            material = material.one_sided();
        }
        if !(0.0..=1.0).contains(&m.lit) || !(m.relief >= 0.0) {
            return Err("its material's `lit` is a share, 0..1, and its `relief` 0 or more".into());
        }
        material = material.lit(m.lit, m.relief);
        if let Some(strength) = distort {
            material = material.distorting(strength);
        }
        Ok(material)
    }

    /// An effect file worked out (`expanded`), read as the format and resolved.
    fn resolve(&self, name: &str, expanded: crate::expand::Expanded) -> Result<Effect, String> {
        let file = expanded.value.as_object().ok_or("an effect file is an object")?;
        let about = match file.get("about") {
            None => String::new(),
            Some(about) => about.as_str().ok_or("`about` is text")?.to_string(),
        };
        let number = |key: &str| file.get(key).and_then(serde_json::Value::as_f64).map(|v| v as f32);
        let duration = number("duration").unwrap_or(f32::INFINITY);
        if !(duration > 0.0) {
            return Err("its duration must be above 0".into());
        }
        let size = number("size").unwrap_or(1.0);
        if !(size > 0.0) {
            return Err("its size must be above 0".into());
        }
        let mut layers = Vec::new();
        for (index, layer) in file.get("layers").and_then(serde_json::Value::as_array).into_iter().flatten().enumerate() {
            let said = layer_name(layer.get("name").and_then(serde_json::Value::as_str).unwrap_or_default(), index);
            let wrong = |e: String| format!("layer `{said}`: {e}");
            let l = LayerFile::read(layer.as_object().cloned().ok_or_else(|| wrong("it is not an object".into()))?).map_err(wrong)?;
            let end = l.end.unwrap_or(duration);
            if l.start < 0.0 || end <= l.start {
                return Err(wrong(format!("its window ({}..{end}) is empty", l.start)));
            }
            if l.start >= duration {
                return Err(wrong(format!("it starts at {} s, when the effect ({duration} s) has ended", l.start)));
            }
            match (&l.what, l.without) {
                (WhatFile::Volume(_), Some(Without::Volumes)) => {
                    return Err(wrong("a volume drawn `without` volumes is never drawn: `without` marks its stand-in".into()));
                }
                (WhatFile::Fog(_), Some(Without::Fog)) => {
                    return Err(wrong("fog drawn `without` fog is never drawn: `without` marks its stand-in".into()));
                }
                (WhatFile::Decal(_), Some(Without::Decals)) => {
                    return Err(wrong("a decal drawn `without` decals is never drawn: `without` marks its stand-in".into()));
                }
                _ => {}
            }
            let inputs = &expanded.inputs;
            let formula = |source: &Option<String>| source.as_deref().map(|s| Formula::read(s, inputs)).transpose();
            let driven = Driven { intensity: formula(&l.intensity_by).map_err(wrong)?, scale: formula(&l.scale_by).map_err(wrong)? };
            let driven = (driven.intensity.is_some() || driven.scale.is_some()).then(|| Box::new(driven));
            let what = match l.what {
                WhatFile::Sprites(e) => What::Sprites(Box::new(self.emitter(*e, inputs).map_err(wrong)?)),
                WhatFile::Ribbon(r) => What::Ribbon(Box::new(self.ribbon(*r, inputs).map_err(wrong)?)),
                WhatFile::Mesh(m) => What::Mesh(Box::new(self.mesh(*m, inputs).map_err(wrong)?)),
                WhatFile::Light(li) => What::Light(LightLayer {
                    color: paint(&li.color, inputs).map_err(wrong)?,
                    intensity: li.intensity,
                    radius: li.radius,
                    flicker: li.flicker,
                }),
                WhatFile::Fog(f) => What::Fog(FogLayer {
                    radius: f.radius,
                    density: f.density,
                    albedo: f.albedo.0,
                    emission: f.emission.0,
                    glow: f.glow,
                    noise: f.noise.clamp(0.0, 1.0),
                }),
                WhatFile::Volume(v) => What::Volume(Box::new(self.volume(*v).map_err(wrong)?)),
                WhatFile::Debris(d) => What::Debris(Box::new(self.debris(*d).map_err(wrong)?)),
                WhatFile::Decal(d) => What::Decal(Box::new(decal(*d).map_err(wrong)?)),
            };
            layers.push(Layer {
                name: l.name,
                role: l.role,
                start: l.start,
                end,
                period: l.period,
                offset: l.offset,
                scale: l.scale,
                intensity: l.intensity,
                at_least: l.at_least,
                below: l.below,
                without: l.without,
                driven,
                what,
            });
        }
        link(&mut layers)?;
        let (beats, low) = target(file, &layers, duration)?;
        let reference = match file.get("reference") {
            None => None,
            Some(reference) => Some(reference.as_str().filter(|r| !r.is_empty()).ok_or("`reference` is a path: the clip or picture it was matched against")?.to_string()),
        };
        Ok(Effect {
            name: name.to_string(),
            about,
            duration,
            size,
            layers,
            part: expanded.part,
            hides: expanded.hides,
            params: expanded.params,
            uses: expanded.uses,
            inputs: expanded.inputs,
            flat: expanded.value,
            beats,
            low,
            reference,
        })
    }

    fn emitter(&self, e: EmitterFile, inputs: &[Input]) -> Result<Emitter, String> {
        let look = match (&e.book, &e.sprite) {
            (Some(book), None) => {
                let t = self.texture(book)?;
                let index = t.book.ok_or_else(|| format!("`{book}` is not a flipbook"))?;
                let b = self.books[index as usize];
                let ramp = match &e.ramp {
                    Some(r) => self.ramp(r)?,
                    None => 0,
                };
                Look::Book { book: index, frames: b.frames, looped: b.looped, ramp, liquid: b.liquid }
            }
            (None, Some(_)) if e.distort.is_some() => return Err("a distortion bends by a `book`'s frames".into()),
            (None, Some(sprite)) => sprite_kind(sprite)?,
            _ => return Err("an emitter shows a `book` or a `sprite`, one of them".into()),
        };
        let trail = match (&e.trail, look) {
            (Some(_), Look::Book { .. }) => {
                return Err("a `book` emitter cannot have a `trail`: a trail follows a procedural `sprite`".into());
            }
            (None, Look::Trail) => return Err("`\"sprite\": \"none\"` draws only a `trail`, and it has none".into()),
            (Some(t), _) => {
                if !(t.length > 0.0) {
                    return Err("its trail's `length` (seconds) must be above 0".into());
                }
                Some(Trail {
                    length: t.length,
                    segments: t.segments.clamp(1, 64),
                    width: t.width.clone(),
                    alpha: t.alpha.clone(),
                    color: paint(&t.color, inputs).map_err(|e| format!("its trail: {e}"))?,
                    u_scale: t.u_scale,
                    material: self.material(&t.material, None).map_err(|e| format!("its trail: {e}"))?,
                })
            }
            (None, _) => None,
        };
        if matches!(look, Look::Book { .. }) && e.color.linear(&[]).is_none() {
            return Err("a `book` emitter's `color` is its smoke's albedo at its birth and its death: at most two colours \
                 (its fire's colours are its `ramp`)"
                .into());
        }
        let body = match (e.shape.body.as_deref(), &e.shape.kind) {
            (None, _) if !e.shape.bones.is_empty() => {
                return Err("its shape names `bones` and has no `body: \"bones\"`".into());
            }
            (None, _) => None,
            (Some(_), Some(_)) => return Err("a shape on a `body` has no `kind`: the body is where it spawns".into()),
            (Some("surface"), None) if e.shape.bones.is_empty() => Some(crate::body::BodyShape { bones: Vec::new() }),
            (Some("surface"), None) => {
                return Err("`body: \"surface\"` is the whole skin: name `bones` with `body: \"bones\"`".into());
            }
            (Some("bones"), None) if e.shape.bones.is_empty() => {
                return Err("`body: \"bones\"` names no `bones`".into());
            }
            (Some("bones"), None) => Some(crate::body::BodyShape { bones: e.shape.bones.clone() }),
            (Some(other), None) => return Err(unknown("body shape", other, names(&crate::body::BODY_SHAPES))),
        };
        if body.is_some() && matches!(look, Look::Book { .. }) && e.distort.is_some() {
            return Err("a distortion is not spawned on a body".into());
        }
        let shape = match e.shape.kind.as_deref().unwrap_or("point") {
            _ if body.is_some() => ShapeKind::Body,
            "point" => ShapeKind::Point,
            "sphere" => ShapeKind::Sphere,
            "disc" => ShapeKind::Disc,
            "ring" => ShapeKind::Ring,
            "cone" => ShapeKind::Cone,
            "line" => ShapeKind::Line,
            "box" => ShapeKind::Box,
            "path" => ShapeKind::Path,
            other => return Err(unknown("shape", other, names(&EMITTER_SHAPES))),
        };
        if e.shape.size != [0.0; 3] && shape != ShapeKind::Box {
            return Err("only a `box` shape has a `size`".into());
        }
        if shape == ShapeKind::Box && (e.shape.size.iter().any(|s| !(*s >= 0.0)) || e.shape.size == [0.0; 3]) {
            return Err("a `box` shape's `size` ([across, up, along], metres) is 0 or more each, and not all 0".into());
        }
        if e.shape.even && shape != ShapeKind::Sphere {
            return Err("only a `sphere` is laid `even`ly".into());
        }
        if shape == ShapeKind::Path && !(e.shape.length > 0.0) {
            return Err("a `path` shape's `length` (seconds of where the effect's origin was) must be above 0".into());
        }
        if !(0.0..=1.0).contains(&e.wind) {
            return Err("its `wind` is a share, 0..1".into());
        }
        let (rate, rate_by) = match &e.spawn.rate {
            AmountFile::Fixed(rate) => (rate.max(0.0), None),
            AmountFile::Formula(source) => (1.0, Some(Formula::read(source, inputs).map_err(|e| format!("`spawn.rate`: {e}"))?)),
        };
        let color = gradient(e.color, inputs).map_err(|e| format!("`color`: {e}"))?;
        let direction = match &e.velocity.direction {
            None => Direction::Outward,
            Some(serde_json::Value::String(s)) => match s.as_str() {
                "outward" => Direction::Outward,
                "random" => Direction::Random,
                "up" => Direction::Frame([0.0, 1.0, 0.0]),
                "down" => Direction::Frame([0.0, -1.0, 0.0]),
                "forward" => Direction::Frame([0.0, 0.0, 1.0]),
                "back" => Direction::Frame([0.0, 0.0, -1.0]),
                "normal" => Direction::Normal,
                other => {
                    let named = unknown("direction", other, names(&DIRECTIONS));
                    return Err(format!("{named} (or [x, y, z] in the effect's frame)"));
                }
            },
            Some(v) => Direction::Frame(serde_json::from_value(v.clone()).map_err(|e| format!("direction: {e}"))?),
        };
        let opens = match &e.book {
            Some(book) => self.texture(book)?.opens,
            None => 0.0,
        };
        let frames = match e.frames {
            FramesFile::Life => Frames::Life(opens),
            FramesFile::Rate(r) => Frames::Rate(r),
            FramesFile::Named(s) if s == "life" => Frames::Life(opens),
            FramesFile::Named(s) => return Err(format!("frames `{s}`: \"life\" or a rate")),
        };
        if e.curl[0] > 0.0 && !(e.curl[1] > 0.0) {
            return Err("its `curl`'s eddies (`[strength, scale, evolve]`) are some metres across: its `scale` is above 0".into());
        }
        if e.life.least <= 0.0 || e.life.most < e.life.least {
            return Err("its life must be above 0, least first".into());
        }
        let lit_default = match look {
            Look::Book { .. } => 1.0,
            _ => 0.0,
        };
        Ok(Emitter {
            look,
            burst: e.spawn.burst,
            rate,
            rate_by,
            per_metre: e.spawn.per_metre.max(0.0),
            most: e.spawn.most,
            life: e.life,
            shape,
            radius: e.shape.radius,
            angle: e.shape.angle.to_radians(),
            length: e.shape.length,
            size3: e.shape.size,
            surface: e.shape.surface,
            even: e.shape.even,
            speed: e.velocity.speed,
            direction,
            spread: e.velocity.spread.to_radians(),
            inherit: e.velocity.inherit,
            gravity: e.gravity,
            drag: e.drag.max(0.0),
            wind: e.wind,
            turbulence: e.turbulence,
            curl: e.curl,
            orbit: e.orbit.to_radians(),
            attract: e.attract.max(0.0),
            size: e.size,
            size_random: e.size_random,
            alpha: e.alpha,
            color,
            glow: e.glow,
            erosion: e.erosion,
            frames,
            lit: e.lit.unwrap_or(lit_default),
            soft: e.soft,
            flat: e.flat,
            spin: e.spin.times(std::f32::consts::PI / 180.0),
            spin_rate: e.spin_rate.times(std::f32::consts::PI / 180.0),
            stretch: e.stretch,
            param: e.param,
            held: e.held,
            attached: e.attached,
            distort: e.distort,
            trail,
            body,
            sim: e.simulate.map(crate::sim::Sim::read).transpose()?.map(Box::new),
        })
    }

    fn ribbon(&self, r: RibbonFile, inputs: &[Input]) -> Result<Ribbon, String> {
        let source = match r.source.as_str() {
            "path" => RibbonSource::Path,
            "wave" => RibbonSource::Wave,
            "helix" => RibbonSource::Helix,
            "line" => RibbonSource::Line,
            "arc" => RibbonSource::Arc,
            other => return Err(unknown("ribbon source", other, names(&RIBBON_SOURCES))),
        };
        if r.branches > 0 && source != RibbonSource::Arc {
            return Err("only an `arc` has `branches`".into());
        }
        if r.rise.is_some() && source != RibbonSource::Wave {
            return Err("only a `wave` has a `rise`".into());
        }
        let arc = source == RibbonSource::Arc;
        if !arc && (r.strikes > 0 || r.core.is_some() || r.heat.is_some() || r.light.is_some()) {
            return Err("only an `arc` has `strikes`, a `core`, a `heat` and a `light`".into());
        }
        let heat = r.heat.unwrap_or(1.0);
        let core = r.core.unwrap_or(ARC_CORE);
        if !(0.0..=1.0).contains(&core) || !(heat >= 0.0) {
            return Err("its `core` is a share, 0..1, and its `heat` 0 or more".into());
        }
        let material = match (arc, &r.material) {
            (true, None) if r.distort.is_none() => VfxMaterial::plain(ARC_GLOW * heat).falling_off(ARC_TIGHT),
            (true, _) => {
                return Err("an `arc` is light and nothing else: it takes no `material` and no `distort` (its `color`, `width`, `core` and `heat` are its look)".into());
            }
            (false, Some(material)) => self.material(material, r.distort)?,
            (false, None) => return Err("it has no `material`: only an `arc` needs none".into()),
        };
        let channel = (arc && core > 0.0).then(|| VfxMaterial::plain(ARC_HEAT * heat).with_shape(1.0, 0.0, 0.0).with_opacity(0.5));
        if r.to.is_some() && !source.spans() {
            return Err("only a `line` or an `arc` runs `to` somewhere".into());
        }
        Ok(Ribbon {
            source,
            length: r.length.max(1e-3),
            segments: r.segments.clamp(1, 256),
            amplitude: r.amplitude,
            rise: r.rise.unwrap_or(0.35 * r.amplitude),
            wavelength: r.wavelength.max(1e-3),
            speed: r.speed,
            phase: r.phase,
            branches: r.branches.min(16),
            to: r.to,
            width: r.width,
            alpha: r.alpha,
            fade: r.fade.unwrap_or_default(),
            color: paint(&r.color, inputs)?,
            u_scale: r.u_scale,
            flat: r.flat,
            strikes: r.strikes,
            material,
            channel,
            core,
            light: r.light,
        })
    }

    fn mesh(&self, m: MeshFile, inputs: &[Input]) -> Result<MeshLayer, String> {
        let Some(&(_, shape, params)) = MESH_SHAPES.iter().find(|(named, ..)| named.0 == m.shape) else {
            return Err(unknown("mesh shape", &m.shape, MESH_SHAPES.iter().map(|(named, ..)| named.0)));
        };
        let mut params = m.params.unwrap_or(params);
        params[3] = match (shape, m.broken) {
            (VfxShape::Band, broken) => broken.unwrap_or(BROKEN),
            (VfxShape::Tube | VfxShape::Sphere | VfxShape::Dome, broken) => broken.unwrap_or(0.0),
            (_, None) => 0.0,
            (_, Some(_)) => return Err("only a `band`, a `tube`, a `sphere` and a `dome` are `broken`".into()),
        }
        .clamp(0.0, 1.0);
        Ok(MeshLayer {
            shape,
            params,
            scale: m.scale,
            dimensions: m.dimensions,
            rotation: m.rotation.map(f32::to_radians),
            spin: m.spin.to_radians(),
            upright: m.upright,
            color: paint(&m.color, inputs)?,
            alpha: m.alpha,
            reveal: m.reveal.unwrap_or([Curve::Constant(0.0), Curve::Constant(1.0)]),
            material: self.material(&m.material, m.distort)?,
        })
    }

    fn volume(&self, v: VolumeFile) -> Result<VolumeLayer, String> {
        let (shape, cone, taper) = match (v.shape.as_str(), v.taper) {
            ("ball", None) => (VfxVolumeShape::Ball, false, 1.0),
            ("ball", Some(_)) => return Err("a ball has no `taper` (a column's, a cone's or a ring's)".into()),
            ("column", taper) => (VfxVolumeShape::Column, false, taper.unwrap_or(1.0)),
            ("cone", taper) => (VfxVolumeShape::Column, true, taper.unwrap_or(0.15)),
            ("ring", taper) => (VfxVolumeShape::Ring, false, taper.unwrap_or(0.25)),
            (other, _) => return Err(unknown("volume shape", other, names(&VOLUME_SHAPES))),
        };
        if !(0.0..=1.0).contains(&taper) {
            return Err("its `taper` is a share, 0..1".into());
        }
        if v.dimensions.iter().any(|d| !(*d > 0.0)) {
            return Err("its `dimensions` (half extents, metres) must be above 0".into());
        }
        let ramp = match &v.ramp {
            Some(ramp) => self.ramp(ramp)?,
            None if v.glow.most() > 0.0 => return Err("it has `glow` and no `ramp` to glow through".into()),
            None => 0,
        };
        Ok(VolumeLayer {
            shape,
            cone,
            dimensions: v.dimensions,
            taper,
            scale: v.scale,
            rotation: v.rotation.map(f32::to_radians),
            upright: v.upright,
            density: v.density,
            albedo: v.albedo.0,
            ramp,
            glow: v.glow,
            heat: v.heat,
            noise: [v.noise.scale.max(0.0), v.noise.billow.clamp(0.0, 1.0), v.noise.warp.clamp(0.0, 1.0)],
            erosion: v.erosion,
            flow: v.flow,
            swirl: v.swirl.to_radians(),
            edge: v.edge.clamp(0.0, 1.0),
            hollow: v.hollow,
            form: [v.cool, v.thin, v.ragged, v.core],
        })
    }
}

fn sprite_kind(name: &str) -> Result<Look, String> {
    Ok(match name {
        "glow" => Look::Particle(Sprite::Glow),
        "puff" => Look::Particle(Sprite::Puff),
        "spark" => Look::Particle(Sprite::Spark),
        "ring" => Look::Particle(Sprite::Ring),
        "drop" => Look::Particle(Sprite::Drop),
        "ripple" => Look::Particle(Sprite::Ripple),
        "flame" => Look::Effect(EffectSprite::Flame),
        "smoke" => Look::Effect(EffectSprite::Smoke),
        "ember" => Look::Effect(EffectSprite::Ember),
        "blaze" => Look::Effect(EffectSprite::Blaze),
        "bolt" => Look::Effect(EffectSprite::Bolt),
        "arc" => Look::Effect(EffectSprite::Arc),
        "bubble" => Look::Effect(EffectSprite::Bubble),
        "shard" => Look::Effect(EffectSprite::Shard),
        "none" => Look::Trail,
        other => return Err(unknown("sprite", other, names(&SPRITES))),
    })
}

/// Every simulated layer of an effect checked, and its events' layers found (`crate::sim::Sim::link`).
fn link(layers: &mut [Layer]) -> Result<(), String> {
    let names: Vec<String> = layers.iter().map(|l| l.name.clone()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let simulated: Vec<bool> = layers.iter().map(|l| matches!(&l.what, What::Sprites(e) if e.sim.is_some())).collect();
    for layer in layers.iter_mut() {
        let What::Sprites(e) = &mut layer.what else { continue };
        let Some(sim) = &mut e.sim else { continue };
        let wrong = |e: String| format!("layer `{}`: {e}", layer.name);
        if layer.role.gameplay > 0.0 {
            return Err(wrong("a `gameplay` layer is never simulated: what a player must see is the same everywhere (simulate an identity or cosmetic layer beside it)".into()));
        }
        if e.distort.is_some() {
            return Err(wrong("a distortion is not simulated".into()));
        }
        if layer.without == Some(Without::Simulation) {
            return Err(wrong("a simulated layer drawn `without` simulation is never simulated: `without` marks a stand-in, and a simulated layer stands in for itself (in closed form)".into()));
        }
        let flows = sim.flow.len() + (e.turbulence[0] > 0.0) as usize + (e.curl[0] > 0.0) as usize;
        if flows > integra_render::vfx_sim::MAX_FLOWS {
            return Err(wrong(format!(
                "it has {flows} flows (its `turbulence` among them, which a simulation rides as a `curl`): at most {}",
                integra_render::vfx_sim::MAX_FLOWS
            )));
        }
        sim.link(&names, &|i| simulated[i]).map_err(wrong)?;
    }
    // What an event spawns is born at the event: of no spawn of its own, at a point or in a ball.
    for layer in layers.iter() {
        let What::Sprites(e) = &layer.what else { continue };
        let Some(sim) = &e.sim else { continue };
        for (key, event) in sim.events() {
            let What::Sprites(child) = &layers[event.layer].what else { continue };
            if child.burst > 0 || child.rate > 0.0 || child.per_metre > 0.0 {
                return Err(format!(
                    "layer `{}`: `simulate.{key}.spawn`: `{}` spawns of its own too: a layer an event spawns into has no `spawn` (make a layer of its own for the events)",
                    layer.name, event.name
                ));
            }
            if !matches!(child.shape, ShapeKind::Point | ShapeKind::Sphere) {
                return Err(format!(
                    "layer `{}`: `simulate.{key}.spawn`: `{}` is born where the event was: its `shape` is a `point` or a `sphere` round it",
                    layer.name, event.name
                ));
            }
        }
    }
    Ok(())
}

fn decal(d: DecalFile) -> Result<DecalLayer, String> {
    let Some(&(_, kind, color)) = MARKS.iter().find(|(named, ..)| named.0 == d.mark) else {
        return Err(unknown("mark", &d.mark, MARKS.iter().map(|(named, ..)| named.0)));
    };
    if d.depth.is_some_and(|depth| !(depth > 0.0)) || !(d.reach >= 0.0) {
        return Err("its `depth` must be above 0 and its `reach` 0 or more".into());
    }
    Ok(DecalLayer {
        kind,
        radius: d.radius,
        opacity: d.opacity,
        color: d.color.map_or(color, |c| c.0),
        glow: d.glow,
        glow_color: d.glow_color.0,
        rotation: d.rotation.times(std::f32::consts::PI / 180.0),
        depth: d.depth,
        ground: d.ground,
        reach: d.reach,
    })
}
