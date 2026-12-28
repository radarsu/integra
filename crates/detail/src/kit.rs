//! Kits: named parts written as JSON, built from the generators (or baked SDF models), drawn by
//! clients as instanced meshes. A game keeps them under one folder (`data/kits/`, say), each by
//! its path there without `.json` (`"wood/stone-lantern"`); a town recipe names which kit a
//! style's role is drawn as (`"kits": { "lantern": "wood/stone-lantern" }`).
//!
//! ```json
//! {
//!   "name": "Stone lantern",
//!   "slots": {
//!     "stone": { "preview": { "color": "#8d8a80", "pattern": "rock", "scale": 0.4 } },
//!     "light": { "preview": { "color": "#ffd9a0", "pattern": "plain", "emissive": 1.5 } }
//!   },
//!   "lods": [14, 45],
//!   "budget": [6000, 1800, 500],
//!   "parts": [
//!     { "name": "shaft", "slot": "stone", "shape": { "lathe": { "profile": [[0.2, 0], [0.18, 1.0]] } } },
//!     { "name": "post", "slot": "stone", "at": [0.25, 1.0, 0.25], "repeat": { "around": 4 },
//!       "shape": { "block": { "min": [-0.04, 0, -0.04], "max": [0.04, 0.5, 0.04] } } },
//!     { "name": "beast", "slot": "gilt", "shape": { "model": "water/ridge-beast.model.json" } }
//!   ]
//! }
//! ```
//!
//! - **Slots.** Materials by name. Whoever places a kit binds each slot to a material of its
//!   own (a town's, [`integra_settlement::Dresser::kit`]); `preview` is how `integra kit` draws
//!   the slot on its own (a look: colour, the surface pattern, its module, roughness, glow).
//! - **Parts.** Each a `shape` (one generator, by its name: `lathe`, `sweep`, `roof`,
//!   `lattice`, `rope`, `streamers`, `stones`, `earthen`, `dome`, `vault`, `arch`, `stairs`,
//!   `block`, `cloth`, `tuft`, `foliage`, `litter`, `drystone`, `paving`, `timber`, `caps`, `plaster`, `coping`, `rubble`, `loose`, `sill`, `leaf`, `footstone`, with that generator's fields; or `model`: an integra-model recipe beside the kits,
//!   baked off the frame by whoever draws it, its coarser levels simplified from it
//!   ([`crate::simplify`]), in a slot,
//!   placed (`at`, `yaw` degrees, `scale`), repeated (`{"around": n}` copies turned round y,
//!   `{"along": {"step": [x, y, z], "count": n}}`, `{"mirror": "x"}` a copy mirrored across
//!   x = 0), at some `levels` only (`[true, true, false]`: not far), `soft` if walked through
//!   (rope, paper, cloth: not held to `PROUD`), and a soft part may `sway` in the wind (0..1:
//!   how far, most at its foot or, lying level, its middle; [`Kit::swaying`]), which a client
//!   draws from the same wind as its plants.
//! - **Plants.** `plants`: what grows in it (a tree in a yard, a pine in its pot), each a plant
//!   recipe of its own ([`crate::plants::Planted`]: `{"name": "maple", "plant": {…}, "seed": 3,
//!   "at": [0, 0, 0], "yaw": 0, "scale": 1}`), its colours its own: it takes no slot. A client
//!   draws them as it draws the wild's ([`Kit::plants`]).
//! - **In the way.** `gives_way` (false): a thin thing standing free that nobody is behind for long (a
//!   camp curtain, a banner on its pole), which a client dissolves where it stands between its camera
//!   and whom it follows, as it does a trunk; never one with a wall in it, which a camera is kept out of.
//! - **Levels.** `lods`: the distances, metres, up to which the near and the mid levels are
//!   drawn; the far level beyond. `budget`: triangles at most at each level, which the game's
//!   tests hold every kit to.

use std::collections::BTreeMap;

use integra_kernel::Pattern;
use integra_settlement::draw::{COPLANAR, settle_mesh, told_apart};
use serde::Deserialize;

use crate::block::Block;
use crate::caps::Caps;
use crate::coping::Coping;
use crate::drystone::{Drystone, Paving};
use crate::earthen::Earthen;
use crate::footstone::Footstone;
use crate::lathe::Lathe;
use crate::lattice::Lattice;
use crate::leaf::Leaf;
use crate::loose::Loose;
use crate::plants::{Planted, grown};
use crate::plaster::Plaster;
use crate::roof::Roof;
use crate::rope::{Rope, Streamers};
use crate::rubble::Rubble;
use crate::sill::Sill;
use crate::simplify::simplify;
use crate::soft::{Cloth, Foliage, Litter, Tuft};
use crate::stairs::Stairs;
use crate::stones::Stones;
use crate::sweep::Sweep;
use crate::timber::Timber;
use crate::vault::{Arch, Dome, Vault};
use crate::{Generator, Lod, Lods, Mesh, Placement, mirrored_x, order};

/// How a slot is drawn on its own (`integra kit`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    /// `#rrggbb`, sRGB.
    pub color: String,
    #[serde(default = "Preview::default_pattern")]
    pub pattern: Pattern,
    #[serde(default = "Preview::default_scale")]
    pub scale: f32,
    #[serde(default = "Preview::default_roughness")]
    pub roughness: f32,
    #[serde(default)]
    pub emissive: f32,
}

impl Preview {
    fn default_pattern() -> Pattern {
        Pattern::Plain
    }
    fn default_scale() -> f32 {
        0.3
    }
    fn default_roughness() -> f32 {
        0.8
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub preview: Preview,
}

/// What a part is.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Lathe(Lathe),
    Sweep(Sweep),
    Roof(Roof),
    Lattice(Lattice),
    Rope(Rope),
    Streamers(Streamers),
    Stones(Stones),
    Earthen(Earthen),
    Dome(Dome),
    Vault(Vault),
    Arch(Arch),
    Stairs(Stairs),
    Block(Block),
    Cloth(Cloth),
    Tuft(Tuft),
    Foliage(Foliage),
    Litter(Litter),
    Drystone(Drystone),
    Paving(Paving),
    Timber(Timber),
    Caps(Caps),
    Plaster(Plaster),
    Coping(Coping),
    Rubble(Rubble),
    Loose(Loose),
    Sill(Sill),
    Leaf(Leaf),
    Footstone(Footstone),
    /// An integra-model recipe (SDF parts, baked into a mesh), by its path beside the kits.
    Model(String),
}

impl Shape {
    fn generator(&self) -> Option<&dyn Generator> {
        Some(match self {
            Shape::Lathe(g) => g,
            Shape::Sweep(g) => g,
            Shape::Roof(g) => g,
            Shape::Lattice(g) => g,
            Shape::Rope(g) => g,
            Shape::Streamers(g) => g,
            Shape::Stones(g) => g,
            Shape::Earthen(g) => g,
            Shape::Dome(g) => g,
            Shape::Vault(g) => g,
            Shape::Arch(g) => g,
            Shape::Stairs(g) => g,
            Shape::Block(g) => g,
            Shape::Cloth(g) => g,
            Shape::Tuft(g) => g,
            Shape::Foliage(g) => g,
            Shape::Litter(g) => g,
            Shape::Drystone(g) => g,
            Shape::Paving(g) => g,
            Shape::Timber(g) => g,
            Shape::Caps(g) => g,
            Shape::Plaster(g) => g,
            Shape::Coping(g) => g,
            Shape::Rubble(g) => g,
            Shape::Loose(g) => g,
            Shape::Sill(g) => g,
            Shape::Leaf(g) => g,
            Shape::Footstone(g) => g,
            Shape::Model(_) => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Repeat {
    /// Copies turned round y, evenly (the first where it is placed).
    Around(u32),
    /// Copies each `step` further on.
    Along { step: [f32; 3], count: u32 },
    /// The part and its mirror across x = 0 (`"x"`).
    Mirror(MirrorAxis),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MirrorAxis {
    X,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub slot: String,
    pub shape: Shape,
    #[serde(default)]
    pub at: [f32; 3],
    /// Degrees about up, +z towards +x.
    #[serde(default)]
    pub yaw: f32,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub repeat: Option<Repeat>,
    #[serde(default = "every")]
    pub levels: [bool; 3],
    #[serde(default)]
    pub soft: bool,
    /// How far it moves in the wind (0: rigid; 1: as far as a long branch's tip), most at its
    /// lowest (cloth hangs from its top) or, if it lies level, its middle. Only soft parts
    /// sway.
    #[serde(default)]
    pub sway: f32,
}

/// Which of a kit's parts [`Kit::build`] builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Parts {
    All,
    /// Only those that are soft, or not.
    Soft,
    Solid,
    /// Only those that do not sway in the wind ([`Kit::swaying`] builds those that do).
    Still,
}

impl Parts {
    fn takes(self, part: &Part) -> bool {
        match self {
            Parts::All => true,
            Parts::Soft => part.soft,
            Parts::Solid => !part.soft,
            Parts::Still => part.sway <= 0.0,
        }
    }
}

pub(crate) fn one() -> f32 {
    1.0
}
fn every() -> [bool; 3] {
    [true; 3]
}

/// A kit as written (see the module docs).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(default)]
    pub slots: BTreeMap<String, Slot>,
    pub lods: [f32; 2],
    pub budget: [usize; 3],
    /// Dissolved where it stands between a camera and whom it follows.
    #[serde(default)]
    pub gives_way: bool,
    #[serde(default)]
    pub parts: Vec<Part>,
    #[serde(default)]
    pub plants: Vec<Planted>,
}

/// A kit, checked: its slots in order (a vertex's material is its slot's index there).
#[derive(Clone, Debug, PartialEq)]
pub struct Kit {
    pub recipe: Recipe,
    /// Its slots' names, in index order.
    pub slots: Vec<String>,
}

/// How many of a baked model's triangles each level keeps (near, mid, far), as shares of all of
/// them.
const KEEP: [f32; 3] = [1.0, 0.05, 0.0115];

/// The most a collapse may cost a baked model's level (near, mid, far), as a share of its size
/// ([`simplify`]): where its shape allows no simpler level within it, the level keeps more
/// triangles (and the kit's budget says so) rather than lose its form.
const ERROR: [f32; 3] = [0.0, 0.01, 0.04];

impl Kit {
    pub fn from_json(text: &str) -> Result<Kit, String> {
        let recipe: Recipe = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let n = &recipe.name;
        if recipe.slots.len() > u16::MAX as usize {
            return Err(format!("`{n}`: slots: at most {}", u16::MAX));
        }
        if !(recipe.lods[0] > 0.0 && recipe.lods[1] > recipe.lods[0]) {
            return Err(format!("`{n}`: lods: two distances, the second further"));
        }
        if recipe.parts.is_empty() && recipe.plants.is_empty() {
            return Err(format!("`{n}`: at least one of parts and plants"));
        }
        for p in &recipe.plants {
            p.check().map_err(|e| format!("`{n}`: plants: {e}"))?;
        }
        for (k, p) in recipe.parts.iter().enumerate() {
            let what = p.name.clone().unwrap_or_else(|| format!("parts[{k}]"));
            if !recipe.slots.contains_key(&p.slot) {
                let known: Vec<&String> = recipe.slots.keys().collect();
                return Err(format!("`{n}`: {what}.slot `{}` is not one of {known:?}", p.slot));
            }
            if p.scale <= 0.0 {
                return Err(format!("`{n}`: {what}.scale: above 0"));
            }
            if !(0.0..=1.0).contains(&p.sway) || (p.sway > 0.0 && !p.soft) {
                return Err(format!("`{n}`: {what}.sway: within 0..1, and only on a soft part"));
            }
        }
        let slots = recipe.slots.keys().cloned().collect();
        Ok(Kit { recipe, slots })
    }

    /// A slot's index.
    pub fn slot(&self, name: &str) -> Option<u16> {
        self.slots.iter().position(|s| s == name).map(|i| i as u16)
    }

    /// The distances up to which its near and mid levels are drawn, metres.
    pub fn until(&self) -> [f32; 2] {
        self.recipe.lods
    }

    /// How near each other two of its faces are one to a depth buffer, at the farthest each level is drawn
    /// (`integra_settlement::draw::told_apart`), metres.
    pub fn told_apart(&self) -> [f32; 3] {
        let [near, mid] = self.until().map(told_apart);
        [near, mid, COPLANAR]
    }

    /// The model recipes it bakes (its `model` parts' paths).
    pub fn models(&self) -> Vec<&str> {
        self.recipe
            .parts
            .iter()
            .filter_map(|p| match &p.shape {
                Shape::Model(path) => Some(path.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Its three levels, every vertex's material its slot's index; `model` hands over each
    /// model part's baked mesh (any material: it is put in the part's slot). Only the parts
    /// `parts` says.
    pub fn build(&self, model: &dyn Fn(&str) -> Option<Mesh>, parts: Parts) -> Result<Lods, String> {
        Ok(self.assemble(model, &|p| parts.takes(p))?.0)
    }

    /// Its plants at its three levels, each level one part per shading: drawn with its other
    /// meshes, as a client draws the plants of its wild.
    pub fn plants(&self) -> [Vec<integra_props::Part>; 3] {
        grown(&self.recipe.plants)
    }

    /// Whether any of its parts sways in the wind.
    pub fn sways(&self) -> bool {
        self.recipe.parts.iter().any(|p| p.sway > 0.0)
    }

    /// The three levels of its parts that sway in the wind, and how far each of their vertices
    /// sways (as a renderer's swaying vertex takes it: 0 rigid, 1 a long branch's tip).
    pub fn swaying(&self, model: &dyn Fn(&str) -> Option<Mesh>) -> Result<(Lods, [Vec<f32>; 3]), String> {
        self.assemble(model, &|p| p.sway > 0.0)
    }

    fn assemble(&self, model: &dyn Fn(&str) -> Option<Mesh>, take: &dyn Fn(&Part) -> bool) -> Result<(Lods, [Vec<f32>; 3]), String> {
        let mut levels: [Mesh; 3] = Default::default();
        let mut sway: [Vec<f32>; 3] = Default::default();
        // The first vertex of every copy of every part, by level.
        let mut firsts: [Vec<u32>; 3] = Default::default();
        for part in &self.recipe.parts {
            if !take(part) {
                continue;
            }
            let slot = self.slot(&part.slot).expect("checked");
            let own: [Option<Mesh>; 3] = match (&part.shape, part.shape.generator()) {
                (_, Some(g)) => Lod::ALL.map(|l| part.levels[l.index()].then(|| g.mesh(l, slot))),
                (Shape::Model(path), None) => {
                    let mut baked = model(path).ok_or_else(|| format!("`{}`: model `{path}` is not baked", self.recipe.name))?;
                    for v in &mut baked.vertices {
                        v.material = slot;
                    }
                    let triangles = baked.triangles() as f32;
                    let coarser = [Lod::Mid, Lod::Far].map(|l| ((triangles * l.pick(KEEP)) as usize, l.pick(ERROR)));
                    let mut made = vec![baked];
                    if part.levels[1] || part.levels[2] {
                        made.extend(simplify(&made[0], &coarser).into_iter().map(|(mesh, _)| mesh));
                    }
                    Lod::ALL.map(|l| part.levels[l.index()].then(|| made[l.index()].clone()))
                }
                _ => unreachable!("every shape but a model has a generator"),
            };
            for (k, mesh) in own.into_iter().enumerate() {
                let Some(mesh) = mesh else { continue };
                let weights = sway_of(&mesh, part.sway);
                for copy in copies(part) {
                    let m = if copy.1 { mirrored_x(&mesh) } else { mesh.clone() };
                    firsts[k].push(levels[k].vertices.len() as u32);
                    levels[k].append(&m.placed(&copy.0));
                    sway[k].extend_from_slice(&weights);
                }
            }
        }
        // No two parts are left sharing a face: a depth buffer would show now one, now the other.
        for ((mesh, firsts), within) in levels.iter_mut().zip(&firsts).zip(self.told_apart()) {
            settle_mesh(mesh, firsts, within);
        }
        // Each level leaves in drawing order, its sway beside its vertices.
        for (mesh, weights) in levels.iter_mut().zip(&mut sway) {
            let (n, m) = (mesh.vertices.len(), mesh.indices.len());
            if let Some(remap) = order::order(&mut mesh.indices, &[m], n, &[n]) {
                order::permute(&mut mesh.vertices, &remap);
                order::permute(weights, &remap);
            }
        }
        Ok((Lods(levels), sway))
    }

    /// Triangles at each level: `lods`, all its parts built, and its plants.
    pub fn triangles(&self, lods: &Lods) -> [usize; 3] {
        let plants = self.plants().map(|level| level.iter().map(integra_props::Part::triangles).sum::<usize>());
        [0, 1, 2].map(|k| lods.0[k].triangles() + plants[k])
    }

    /// The box its near level fills: `lods`, all its parts built, and its plants.
    pub fn bounds(&self, lods: &Lods) -> ([f32; 3], [f32; 3]) {
        let [near, ..] = self.plants();
        let leaves = near.iter().flat_map(|part| &part.vertices).map(|v| v.position);
        (lods.0[0].vertices.iter().map(|v| v.position).chain(leaves))
            .map(|p| (p, p))
            .reduce(|(lo, hi), (p, _)| ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))))
            .unwrap_or_default()
    }

    /// Whether `lods` and its plants keep to its budget; else which level is over and by how much.
    pub fn check_budget(&self, lods: &Lods) -> Result<(), String> {
        for (k, have) in self.triangles(lods).into_iter().enumerate() {
            let may = self.recipe.budget[k];
            if have > may {
                let level = ["near", "mid", "far"][k];
                return Err(format!("`{}`: {have} triangles at its {level} level, over its budget of {may}", self.recipe.name));
            }
        }
        Ok(())
    }
}

/// How far each vertex of a part's mesh sways, `sway` at most: from nothing at its top to all
/// of it at its foot (a hanging thing), or, if it lies level (lower than a quarter of its
/// breadth), from nothing at its edges to all of it in its middle.
fn sway_of(mesh: &Mesh, sway: f32) -> Vec<f32> {
    if sway <= 0.0 {
        return vec![0.0; mesh.vertices.len()];
    }
    let (lo, hi) = mesh.bounds();
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let level = size[1] < 0.25 * size[0].max(size[2]);
    mesh.vertices
        .iter()
        .map(|v| {
            let p = v.position;
            let t = if level {
                let fx = 1.0 - ((p[0] - (lo[0] + hi[0]) * 0.5).abs() / (size[0] * 0.5).max(1e-4));
                let fz = 1.0 - ((p[2] - (lo[2] + hi[2]) * 0.5).abs() / (size[2] * 0.5).max(1e-4));
                fx.min(fz)
            } else {
                (hi[1] - p[1]) / size[1].max(1e-4)
            };
            sway * t.clamp(0.0, 1.0)
        })
        .collect()
}

/// Where each copy of a part goes, and whether it is mirrored (before it is placed).
fn copies(part: &Part) -> Vec<(Placement, bool)> {
    let place = Placement { at: part.at, yaw: part.yaw.to_radians(), scale: part.scale };
    match &part.repeat {
        None => vec![(place, false)],
        Some(Repeat::Around(n)) => (0..(*n).max(1))
            .map(|k| {
                let turn = k as f32 / (*n).max(1) as f32 * std::f32::consts::TAU;
                let round = Placement::at([0.0; 3]).turned(turn);
                (Placement { at: round.point(part.at), yaw: place.yaw + turn, scale: part.scale }, false)
            })
            .collect(),
        Some(Repeat::Along { step, count }) => (0..(*count).max(1))
            .map(|k| {
                let f = k as f32;
                (Placement { at: [part.at[0] + step[0] * f, part.at[1] + step[1] * f, part.at[2] + step[2] * f], ..place }, false)
            })
            .collect(),
        Some(Repeat::Mirror(MirrorAxis::X)) => {
            let mirror = Placement { at: [-part.at[0], part.at[1], part.at[2]], yaw: -place.yaw, scale: part.scale };
            vec![(place, false), (mirror, true)]
        }
    }
}

/// A game's kits, by key (their path under its kits' folder without `.json`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub kits: BTreeMap<String, Kit>,
}

impl Library {
    /// Every kit of `files` (`(path under the kits' folder, text)`): each `.json` but the model
    /// recipes beside them (`.model.json`).
    pub fn parse<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Library, String> {
        let mut kits = BTreeMap::new();
        for (path, text) in files {
            if path.ends_with(".model.json") {
                continue;
            }
            let Some(key) = path.strip_suffix(".json") else { continue };
            let kit = Kit::from_json(text).map_err(|e| format!("kits/{path}: {e}"))?;
            kits.insert(key.to_string(), kit);
        }
        Ok(Library { kits })
    }

    pub fn get(&self, key: &str) -> Option<&Kit> {
        self.kits.get(key)
    }
}
