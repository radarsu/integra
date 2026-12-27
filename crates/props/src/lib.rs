//! # integra-props
//!
//! Props as data. A recipe (JSON) describes a **plant** (a trunk, branches in levels, each level
//! growing from the one before, leaf cards on the outer twigs, or a tuft of blades) or a **rock**
//! (a stone chiselled by random planes, weathered, mossy on top), and a seed turns it into a
//! [`Prop`]: one mesh per surface, with per-vertex colour, baked occlusion, how far each vertex
//! sways in the wind and the parameters a renderer's surface shading reads (bark coordinates,
//! leaf-card coordinates and patterns, moss on stone). Every seed is a different plant
//! of the same kind; [`build`] makes it at a level of detail.
//!
//! ```text
//! recipe.json + seed + detail ─► plant: trunk ─► branch levels ─► leaf cards / blades ─► crown normals, occlusion, sway ─┐
//!                               rock:  sphere ─► noise ─► facet cuts ─► bedded base ─► moss, occlusion ──────────────────┴► Prop { parts }
//! ```
//!
//! Conventions: metres, Y up, base at the origin (where the prop meets the ground), linear RGB,
//! triangles counter-clockwise seen from outside, each part in drawing order (its triangles
//! ordered for the vertex cache, its vertices by first use: integra-detail's `order`). Leaf
//! cards are single quads meant to be drawn from both sides; their normals point out of the
//! crown, not along the card, so a crown shades like one volume.
//!
//! This is presentation: nothing here enters a simulation, and any float math is fine.

pub mod math;
use integra_math::color::{MISSING, hex_linear};
use integra_mesh::order;
mod culm;
mod plant;
mod rock;

use serde::Deserialize;
use serde_json::Value;

pub use crate::culm::{Age, Culms};
pub use crate::plant::{Blades, Leaves, Level, Pattern, Plant, Trunk};
pub use crate::rock::{Moss, Rock};

/// How a part's surface is drawn (the renderer's shading of the same name reads the vertices'
/// `params`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shading {
    /// Vertex colour only.
    Plain,
    /// Natural ground detail: `params` are the `[rock, soil, grass]` weights.
    Ground,
    /// Weathered stone: `params[0]` is how much moss covers it (the colour already has it).
    Stone,
    /// Bark: `params[0..2]` are metres around and along the branch.
    Bark,
    /// Leaf cards: `params[0..2]` the card's coordinates (0..1 plus a whole-number offset per
    /// card), `params[2]` the [`Pattern`].
    Foliage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Linear RGB.
    pub color: [f32; 3],
    /// Sky light reaching it, 0..1 (inside a crown, under a rock's overhang: less).
    pub occlusion: f32,
    /// How far it sways in the wind: 0 rigid, 1 a long branch's tip.
    pub sway: f32,
    pub params: [f32; 3],
}

/// One surface of a prop: everything drawn with one shading.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub shading: Shading,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Part {
    pub fn new(shading: Shading) -> Part {
        Part { shading, vertices: Vec::new(), indices: Vec::new() }
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A generated prop.
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub name: String,
    /// Non-empty parts, in drawing order.
    pub parts: Vec<Part>,
    /// Bounds of every vertex: `(min, max)`.
    pub bounds: ([f32; 3], [f32; 3]),
}

impl Prop {
    pub fn triangles(&self) -> usize {
        self.parts.iter().map(Part::triangles).sum()
    }

    /// From the parts as built, each with its bounds when the builder already knows them.
    fn new(name: &str, built: Vec<(Part, Option<Bounds>)>) -> Prop {
        let built: Vec<(Part, Option<Bounds>)> = built.into_iter().filter(|(p, _)| !p.indices.is_empty()).collect();
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for (part, known) in &built {
            let (l, h) = known.unwrap_or_else(|| bounds(&part.vertices));
            for a in 0..3 {
                lo[a] = math::min(lo[a], l[a]);
                hi[a] = math::max(hi[a], h[a]);
            }
        }
        if built.is_empty() {
            (lo, hi) = ([0.0; 3], [0.0; 3]);
        }
        let parts = built
            .into_iter()
            .map(|(mut part, _)| {
                let (n, m) = (part.vertices.len(), part.indices.len());
                if let Some(remap) = order::order(&mut part.indices, &[m], n, &[n]) {
                    order::permute(&mut part.vertices, &remap);
                }
                part
            })
            .collect();
        Prop { name: name.to_string(), parts, bounds: (lo, hi) }
    }
}

/// Bounds of positions: `(min, max)`.
pub(crate) type Bounds = ([f32; 3], [f32; 3]);

/// The bounds of `vertices`' positions (`f32::MAX`, `f32::MIN` when empty).
fn bounds(vertices: &[Vertex]) -> Bounds {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in vertices {
        for a in 0..3 {
            lo[a] = math::min(lo[a], v.position[a]);
            hi[a] = math::max(hi[a], v.position[a]);
        }
    }
    (lo, hi)
}

/// How finely to build a prop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Detail {
    /// Everything: up close.
    Full,
    /// Tens of metres away: the same plant (same seed, same branches) without its finest twigs,
    /// fewer and larger leaf cards, fewer sides; a coarser rock.
    Far,
    /// Across a valley: only the trunk is geometry, the crown a few large cards; a coarse rock.
    Distant,
    /// Across kilometres (land far below or beyond the play space): a trunk stub and a handful
    /// of large cards keeping the crown's outline, a few pixels on screen; the coarsest rock.
    Horizon,
}

impl Detail {
    pub const ALL: [Detail; 4] = [Detail::Full, Detail::Far, Detail::Distant, Detail::Horizon];
    /// How many levels there are: `ALL.len()`.
    pub const COUNT: usize = 4;

    /// Up to how far [`Detail::Full`], then [`Detail::Far`], then [`Detail::Distant`] are drawn
    /// for a prop 8 m tall or taller, metres; smaller props switch sooner (see [`Detail::at`]).
    pub const RANGES: [f32; 3] = [35.0, 110.0, 380.0];

    /// Scale the distance thresholds with the picture's focal length in pixels, relative to
    /// 1080 pixels high at a 60-degree vertical FOV. A lower render resolution or wider lens
    /// switches sooner; zooming in retains detail farther away. Computed once per gathering,
    /// not per prop. This uses apparent size, not a measured simplification error bound.
    pub fn projection_scale(fov_y: f32, render_height: u32) -> f32 {
        const REFERENCE_TAN: f32 = 0.57735026; // tan(60 degrees / 2)
        render_height.max(1) as f32 / 1080.0 * REFERENCE_TAN / (fov_y * 0.5).tan().max(1e-4)
    }

    /// The detail to draw a prop `height` metres tall at `distance` metres from the eye: full
    /// within [`Detail::RANGES`]`[0]`, far within `[1]`, distant within `[2]`, horizon beyond. A
    /// prop under 8 m switches sooner, in proportion down to 0.4 of the ranges (a bush loses its
    /// finest leaves at 14 m, a tree at 35 m).
    pub fn at(distance: f32, height: f32) -> Detail {
        let k = Detail::scale(height);
        if distance < Detail::RANGES[0] * k {
            Detail::Full
        } else if distance < Detail::RANGES[1] * k {
            Detail::Far
        } else if distance < Detail::RANGES[2] * k {
            Detail::Distant
        } else {
            Detail::Horizon
        }
    }

    /// Where [`Detail::Horizon`] starts for a prop `height` metres tall, metres (see
    /// [`Detail::at`]): where a caller drawing impostors hands the prop over to them.
    pub fn horizon_from(height: f32) -> f32 {
        Detail::RANGES[2] * Detail::scale(height)
    }

    /// How [`Detail::RANGES`] grow with the scale `s` of a prop `height` metres tall at scale 1:
    /// multiplied by `clamp(s × law[0], law[1], law[2])` (what [`Detail::at`] does with its
    /// height; a renderer picking levels per instance by its scale, such as an LOD set's size law,
    /// is given this).
    pub fn size_law(height: f32) -> [f32; 3] {
        [height / 8.0, 0.4, 1.0]
    }

    /// What [`Detail::RANGES`] are multiplied by for a prop `height` metres tall.
    fn scale(height: f32) -> f32 {
        (height / 8.0).clamp(0.4, 1.0)
    }

    /// Index in [`Detail::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The finest level of detail at which `recipe` (built from its first seed) has at most
/// `triangles` triangles; the coarsest when none does. Small things drawn by the thousand (a
/// pebble needs no boulder's facets) are built from there.
pub fn finest_within(recipe: &Recipe, triangles: usize) -> Detail {
    Detail::ALL.into_iter().find(|&d| build(recipe, 1, d).triangles() <= triangles).unwrap_or(Detail::Horizon)
}

/// Which of `count` variants (built from different seeds) the prop numbered `index` uses: a hash,
/// so neighbours differ and the choice is the same on every run and machine.
pub fn variant(index: u64, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (integra_math::random::mix(index) % count as u64) as usize
}

/// A prop recipe.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub plant: Option<Plant>,
    #[serde(default)]
    pub rock: Option<Rock>,
}

impl Recipe {
    /// Whether `value` is meant as a prop recipe (it has a `plant` or a `rock`), so a caller
    /// holding a file of either this or another kind of recipe knows which to read it as.
    pub fn is_prop(value: &Value) -> bool {
        value.get("plant").is_some() || value.get("rock").is_some()
    }

    pub fn from_json(text: &str) -> Result<Recipe, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Recipe::from_value(value)
    }

    pub fn from_value(value: Value) -> Result<Recipe, String> {
        let recipe: Recipe = serde_json::from_value(value).map_err(|e| e.to_string())?;
        recipe.validate()?;
        Ok(recipe)
    }

    /// Whether it can be built ([`Recipe::from_value`] has asked already).
    pub fn validate(&self) -> Result<(), String> {
        let n = &self.name;
        match (&self.plant, &self.rock) {
            (Some(plant), None) => plant.validate().map_err(|e| format!("`{n}`: plant: {e}")),
            (None, Some(rock)) => rock.validate().map_err(|e| format!("`{n}`: rock: {e}")),
            _ => Err(format!("`{n}`: a prop recipe needs exactly one of `plant` and `rock`")),
        }
    }
}

/// Build `recipe` for `seed` at `detail`.
pub fn build(recipe: &Recipe, seed: u64, detail: Detail) -> Prop {
    let parts = match (&recipe.plant, &recipe.rock) {
        (Some(plant), _) => plant::build(plant, seed, detail),
        (_, Some(rock)) => rock::build(rock, seed, detail).into_iter().map(|part| (part, None)).collect(),
        _ => Vec::new(),
    };
    Prop::new(&recipe.name, parts)
}

/// Colours of a recipe, checked when it is read, so building never fails.
fn colors(list: &[String]) -> Vec<[f32; 3]> {
    list.iter().map(|c| hex_linear(c).unwrap_or(MISSING)).collect()
}

fn check_colors(what: &str, list: &[String]) -> Result<(), String> {
    if list.is_empty() {
        return Err(format!("{what}: needs at least one colour"));
    }
    for c in list {
        hex_linear(c).map_err(|e| format!("{what}: `{c}`: {e}"))?;
    }
    Ok(())
}

fn check_range(what: &str, r: [f32; 2]) -> Result<(), String> {
    if r.iter().all(|v| v.is_finite()) && r[0] <= r[1] {
        Ok(())
    } else {
        Err(format!("{what}: expected [low, high], got {r:?}"))
    }
}

fn check_positive(what: &str, x: f32) -> Result<(), String> {
    if x.is_finite() && x > 0.0 { Ok(()) } else { Err(format!("{what}: must be positive, is {x}")) }
}

#[cfg(test)]
mod tests;
