//! Surface detail: what makes a baked surface read as cloth, leather or metal rather than smooth
//! plastic. Baking a model with detail on (any material with a `preset` or `detail` layers, any
//! part with `detail`, or a recipe-level `"detail"`) gives every surface without a texture of its
//! own (SDF parts, imported meshes' untextured surfaces and their `paint`ed areas) UV charts
//! ([`crate::unwrap`]) in the model's texture atlas, and bakes into them, texel by texel:
//!
//! - **Normals** from the field sampled far finer than the mesh (bevels, rounded edges, blends,
//!   creases that the 8–11 mm grid cannot hold), plus the height of the detail layers.
//! - **Ambient occlusion** from the field (under collars, between pouches, inside folds).
//! - **Curvature** (convex edges, concave cavities), which drives wear and grime.
//! - **Colour, roughness, metalness** from the material and its layers.
//!
//! The base colour map of such a surface is a *multiplier* of its material's colour (×4 range,
//! 1 = unchanged; the [`crate::bake::DETAIL`] vertex bit), so recolouring a material at run time
//! (a player's colour) keeps its detail.
//!
//! # Layers (recipe JSON)
//!
//! A material's `"detail": [...]` (replacing its preset's) and a part's `"detail": [...]` (added,
//! on the surface the part decides) list layers, each an object with one key. Lengths are
//! metres; `angle` is degrees, turning a pattern on the surface; colours `"#rrggbb"`. Every field
//! is optional (defaults after `=`).
//!
//! | layer | what | fields |
//! |---|---|---|
//! | `weave` | woven threads, over and under | `scale` thread spacing = 0.0025, `depth` = 0.0003, `angle` = 0, `twill` diagonal weave = false |
//! | `knit` | knitted / ribbed columns | `scale` column width = 0.004, `depth` = 0.0006, `angle` = 0 |
//! | `grain` | leather grain: pebbles and creases | `scale` = 0.003, `depth` = 0.00025 |
//! | `wrinkles` | fine creases along the part | `scale` = 0.02, `depth` = 0.0006, `angle` = 0 |
//! | `brushed` | metal brushing streaks | `scale` = 0.0015, `strength` = 0.5, `angle` = 0 |
//! | `scratches` | thin random scratches | `scale` cell size = 0.02, `strength` = 0.5, `width` = 0.0004 |
//! | `variation` | mottled colour and roughness | `scale` = 0.06, `strength` = 0.08, `roughness` = 0.06 |
//! | `edge_wear` | worn convex edges | `radius` edges sharper than this wear = 0.012, `strength` = 0.6, `color` = lighter, `roughness` change = -0.15 |
//! | `grime` | dirt in cavities and occluded areas | `strength` = 0.5, `color` = "#2b241c", `roughness` change = 0.15 |
//! | `quilting` | stitched diamond quilting | `spacing` = 0.035, `angle` = 45, `depth` = 0.0015, `width` = 0.003 |
//! | `stitches` | stitch dashes beside seams | `spacing` = 0.007, `inset` from the seam = 0.004, `width` = 0.0016, `depth` = 0.0004, `color` = a little lighter |
//! | `seams` | sewn seam grooves along boundaries | `width` = 0.002, `depth` = 0.0008 |
//! | `folds` | compression folds near the part's ends (joints); real geometry on SDF parts | `spacing` = 0.035, `depth` = 0.003, `reach` = 0.09 |
//! | `moss` | moss and lichen grown on what faces up, deepest in its hollows: patchy cushions | `color` = "#3a4424", `amount` share of the up-facing surface it covers = 0.5, `facing` how far up a surface must face (its normal's height) = 0.5, `scale` patch size = 0.04, `depth` cushion height = 0.0012 |
//! | `streaks` | dark runs of rain water down what faces sideways, from its ledges | `color` = "#26231e", `strength` = 0.5, `scale` streak width = 0.006, `length` = 0.12 |
//!
//! **Seams** are where a surface meets another material or (on SDF parts of one material) where
//! one part's surface gives way to another's: a pocket on a vest, a sole under a boot, a cuff.
//! Patterns run along each part's axis (a capsule's `a`→`b`, otherwise its bone towards its
//! first child) and around it, so weave follows a sleeve and wraps a leg; the wrap closes at the
//! back (or underside), where garments have their seams.
//!
//! # Presets
//!
//! `"preset": "<name>"` on a material sets defaults for the factors it leaves out (roughness,
//! metalness, sheen, subsurface, anisotropy) and its layers: `cotton`, `canvas`, `wool`,
//! `linen`, `silk`, `knit`, `leather`, `suede`, `rubber`, `rope`, `wood`, `lacquer`, `steel`,
//! `iron`, `brass`, `bronze`, `gold`, `skin`, `hair`.
//!
//! # Settings
//!
//! Recipe-level `"detail": {"texel": 0.0015, "ao": 1}`: texel size in metres (the atlas grows to
//! fit; it is coarsened when the charts would not fit a 4096 atlas) and ambient occlusion
//! strength; `"detail": false` turns baking off.

use std::collections::{BTreeMap, HashMap};

use integra_math::color::{hex_linear, linear_to_srgb8};
use serde::Deserialize;

use integra_math::ease::smoothstep;
use integra_math::vec::weld_key;

use crate::bake::Textures;
use crate::math::V3;
use crate::recipe::{Material, Model, Op, Part, Shape, Skeleton};
use crate::sdf::Field;
use crate::texture::{AtlasLayout, PADDING, RegionId};
use crate::unwrap::Unwrap;

/// Texel size when a recipe names none, in metres.
pub const DEFAULT_TEXEL: f32 = 0.0015;
/// The base colour map of a detailed surface holds `multiplier / COLOR_RANGE`.
pub const COLOR_RANGE: f32 = 4.0;

// ---- recipe format ------------------------------------------------------------------------------

/// The recipe-level `detail`: on/off, or settings.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DetailSpec {
    On(bool),
    Settings(SettingsSpec),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsSpec {
    #[serde(default)]
    texel: Option<f32>,
    #[serde(default)]
    ao: Option<f32>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

/// How detail is baked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Metres per texel.
    pub texel: f32,
    /// Ambient occlusion strength (0 none).
    pub ao: f32,
}

/// Settings from the recipe's `detail`; on by default when any material or part has layers.
pub(crate) fn settings(spec: Option<&DetailSpec>, layered: bool) -> Result<Option<Settings>, String> {
    let defaults = Settings { texel: DEFAULT_TEXEL, ao: 1.0 };
    Ok(match spec {
        Some(DetailSpec::On(false)) => None,
        Some(DetailSpec::On(true)) => Some(defaults),
        None if layered => Some(defaults),
        None => None,
        Some(DetailSpec::Settings(s)) => {
            let texel = s.texel.unwrap_or(DEFAULT_TEXEL);
            if !(0.0003..=0.02).contains(&texel) {
                return Err(format!("detail texel {texel} m is outside 0.0003..0.02"));
            }
            Some(Settings { texel, ao: s.ao.unwrap_or(1.0).clamp(0.0, 4.0) })
        }
    })
}

/// One layer as written: `{"weave": {"scale": 0.003}}`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LayerSpec {
    Weave { scale: Option<f32>, depth: Option<f32>, angle: Option<f32>, twill: Option<bool> },
    Knit { scale: Option<f32>, depth: Option<f32>, angle: Option<f32> },
    Grain { scale: Option<f32>, depth: Option<f32> },
    Wrinkles { scale: Option<f32>, depth: Option<f32>, angle: Option<f32> },
    Brushed { scale: Option<f32>, strength: Option<f32>, angle: Option<f32> },
    Scratches { scale: Option<f32>, strength: Option<f32>, width: Option<f32> },
    Variation { scale: Option<f32>, strength: Option<f32>, roughness: Option<f32> },
    EdgeWear { radius: Option<f32>, strength: Option<f32>, color: Option<String>, roughness: Option<f32> },
    Grime { strength: Option<f32>, color: Option<String>, roughness: Option<f32> },
    Quilting { spacing: Option<f32>, angle: Option<f32>, depth: Option<f32>, width: Option<f32> },
    Stitches { spacing: Option<f32>, inset: Option<f32>, width: Option<f32>, depth: Option<f32>, color: Option<String> },
    Seams { width: Option<f32>, depth: Option<f32> },
    Folds { spacing: Option<f32>, depth: Option<f32>, reach: Option<f32> },
    Moss { color: Option<String>, amount: Option<f32>, facing: Option<f32>, scale: Option<f32>, depth: Option<f32> },
    Streaks { color: Option<String>, strength: Option<f32>, scale: Option<f32>, length: Option<f32> },
}

/// A resolved layer (lengths in metres, angles in radians, colours linear RGB).
#[derive(Clone, Debug, PartialEq)]
pub enum Layer {
    Weave { scale: f32, depth: f32, angle: f32, twill: bool },
    Knit { scale: f32, depth: f32, angle: f32 },
    Grain { scale: f32, depth: f32 },
    Wrinkles { scale: f32, depth: f32, angle: f32 },
    Brushed { scale: f32, strength: f32, angle: f32 },
    Scratches { scale: f32, strength: f32, width: f32 },
    Variation { scale: f32, strength: f32, roughness: f32 },
    EdgeWear { radius: f32, strength: f32, color: Option<[f32; 3]>, roughness: f32 },
    Grime { strength: f32, color: [f32; 3], roughness: f32 },
    Quilting { spacing: f32, angle: f32, depth: f32, width: f32 },
    Stitches { spacing: f32, inset: f32, width: f32, depth: f32, color: Option<[f32; 3]> },
    Seams { width: f32, depth: f32 },
    Folds { spacing: f32, depth: f32, reach: f32 },
    Moss { color: [f32; 3], amount: f32, facing: f32, scale: f32, depth: f32 },
    Streaks { color: [f32; 3], strength: f32, scale: f32, length: f32 },
}

pub(crate) fn resolve_layers(specs: &[LayerSpec]) -> Result<Vec<Layer>, String> {
    specs.iter().map(resolve_layer).collect()
}

fn resolve_layer(spec: &LayerSpec) -> Result<Layer, String> {
    let len = |v: Option<f32>, d: f32, what: &str| -> Result<f32, String> {
        let v = v.unwrap_or(d);
        if v > 0.0 && v < 1.0 { Ok(v) } else { Err(format!("detail `{what}` must be between 0 and 1 m")) }
    };
    let depth = |v: Option<f32>, d: f32| v.unwrap_or(d).clamp(-0.02, 0.02);
    let unit = |v: Option<f32>, d: f32| v.unwrap_or(d).clamp(0.0, 1.0);
    let deg = |v: Option<f32>, d: f32| v.unwrap_or(d).to_radians();
    let color = |c: &Option<String>| -> Result<Option<[f32; 3]>, String> {
        c.as_deref().map(|c| hex_linear(c).map_err(|e| format!("detail: colour `{c}`: {e}"))).transpose()
    };
    use LayerSpec as S;
    Ok(match spec {
        S::Weave { scale, depth: d, angle, twill } => Layer::Weave {
            scale: len(*scale, 0.0025, "scale")?,
            depth: depth(*d, 0.0003),
            angle: deg(*angle, 0.0),
            twill: twill.unwrap_or(false),
        },
        S::Knit { scale, depth: d, angle } => {
            Layer::Knit { scale: len(*scale, 0.004, "scale")?, depth: depth(*d, 0.0006), angle: deg(*angle, 0.0) }
        }
        S::Grain { scale, depth: d } => Layer::Grain { scale: len(*scale, 0.003, "scale")?, depth: depth(*d, 0.00025) },
        S::Wrinkles { scale, depth: d, angle } => {
            Layer::Wrinkles { scale: len(*scale, 0.02, "scale")?, depth: depth(*d, 0.0006), angle: deg(*angle, 0.0) }
        }
        S::Brushed { scale, strength, angle } => Layer::Brushed {
            scale: len(*scale, 0.0015, "scale")?,
            strength: unit(*strength, 0.5),
            angle: deg(*angle, 0.0),
        },
        S::Scratches { scale, strength, width } => Layer::Scratches {
            scale: len(*scale, 0.02, "scale")?,
            strength: unit(*strength, 0.5),
            width: len(*width, 0.0004, "width")?,
        },
        S::Variation { scale, strength, roughness } => Layer::Variation {
            scale: len(*scale, 0.06, "scale")?,
            strength: unit(*strength, 0.08),
            roughness: roughness.unwrap_or(0.06).clamp(-1.0, 1.0),
        },
        S::EdgeWear { radius, strength, color: c, roughness } => Layer::EdgeWear {
            radius: len(*radius, 0.012, "radius")?,
            strength: unit(*strength, 0.6),
            color: color(c)?,
            roughness: roughness.unwrap_or(-0.15).clamp(-1.0, 1.0),
        },
        S::Grime { strength, color: c, roughness } => Layer::Grime {
            strength: unit(*strength, 0.5),
            color: color(c)?.unwrap_or(hex_linear("#2b241c").unwrap()),
            roughness: roughness.unwrap_or(0.15).clamp(-1.0, 1.0),
        },
        S::Quilting { spacing, angle, depth: d, width } => Layer::Quilting {
            spacing: len(*spacing, 0.035, "spacing")?,
            angle: deg(*angle, 45.0),
            depth: depth(*d, 0.0015),
            width: len(*width, 0.003, "width")?,
        },
        S::Stitches { spacing, inset, width, depth: d, color: c } => Layer::Stitches {
            spacing: len(*spacing, 0.007, "spacing")?,
            inset: inset.unwrap_or(0.004).clamp(0.0, SEAM_REACH * 0.8),
            width: len(*width, 0.0016, "width")?,
            depth: depth(*d, 0.0004),
            color: color(c)?,
        },
        S::Seams { width, depth: d } => Layer::Seams { width: len(*width, 0.002, "width")?, depth: depth(*d, 0.0008) },
        S::Folds { spacing, depth: d, reach } => Layer::Folds {
            spacing: len(*spacing, 0.035, "spacing")?,
            depth: depth(*d, 0.003),
            reach: len(*reach, 0.09, "reach")?,
        },
        S::Moss { color: c, amount, facing, scale, depth: d } => Layer::Moss {
            color: color(c)?.unwrap_or(hex_linear("#3a4424").unwrap()),
            amount: unit(*amount, 0.5),
            facing: facing.unwrap_or(0.5).clamp(-1.0, 1.0),
            scale: len(*scale, 0.04, "scale")?,
            depth: depth(*d, 0.0012),
        },
        S::Streaks { color: c, strength, scale, length } => Layer::Streaks {
            color: color(c)?.unwrap_or(hex_linear("#26231e").unwrap()),
            strength: unit(*strength, 0.5),
            scale: len(*scale, 0.006, "scale")?,
            length: len(*length, 0.12, "length")?,
        },
    })
}

// ---- presets ------------------------------------------------------------------------------------

/// A named, physically plausible material: surface factors and detail layers.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub roughness: f32,
    pub metalness: f32,
    pub sheen: f32,
    pub subsurface: f32,
    pub anisotropy: f32,
    layers: fn() -> Vec<Layer>,
}

impl Preset {
    pub fn layers(&self) -> Vec<Layer> {
        (self.layers)()
    }
}

fn cloth(scale: f32, depth: f32, twill: bool) -> Vec<Layer> {
    vec![
        Layer::Weave { scale, depth, angle: 0.0, twill },
        Layer::Variation { scale: 0.05, strength: 0.06, roughness: 0.04 },
        Layer::Seams { width: 0.0018, depth: 0.0007 },
        Layer::Grime { strength: 0.35, color: [0.024, 0.018, 0.012], roughness: 0.08 },
    ]
}

fn metal(brushed: f32, scratches: f32, wear: f32) -> Vec<Layer> {
    vec![
        Layer::Brushed { scale: 0.0015, strength: brushed, angle: 0.0 },
        Layer::Scratches { scale: 0.02, strength: scratches, width: 0.0004 },
        Layer::Variation { scale: 0.04, strength: 0.05, roughness: 0.08 },
        Layer::EdgeWear { radius: 0.012, strength: wear, color: None, roughness: -0.15 },
        Layer::Grime { strength: 0.45, color: [0.02, 0.017, 0.013], roughness: 0.2 },
    ]
}

const PRESETS: &[Preset] = &[
    Preset {
        name: "cotton",
        roughness: 0.85,
        metalness: 0.0,
        sheen: 0.35,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || cloth(0.0032, 0.0004, false),
    },
    Preset {
        name: "canvas",
        roughness: 0.9,
        metalness: 0.0,
        sheen: 0.25,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || cloth(0.004, 0.0005, false),
    },
    Preset {
        name: "linen",
        roughness: 0.88,
        metalness: 0.0,
        sheen: 0.3,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            let mut l = cloth(0.003, 0.00035, false);
            l.push(Layer::Wrinkles { scale: 0.015, depth: 0.0004, angle: 0.0 });
            l
        },
    },
    Preset {
        name: "wool",
        roughness: 0.95,
        metalness: 0.0,
        sheen: 0.6,
        subsurface: 0.05,
        anisotropy: 0.0,
        layers: || cloth(0.0035, 0.0004, true),
    },
    Preset {
        name: "silk",
        roughness: 0.4,
        metalness: 0.0,
        sheen: 0.8,
        subsurface: 0.0,
        anisotropy: 0.3,
        layers: || cloth(0.0015, 0.00012, false),
    },
    Preset {
        name: "knit",
        roughness: 0.92,
        metalness: 0.0,
        sheen: 0.5,
        subsurface: 0.05,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Knit { scale: 0.004, depth: 0.0006, angle: 0.0 },
                Layer::Variation { scale: 0.05, strength: 0.05, roughness: 0.03 },
                Layer::Grime { strength: 0.3, color: [0.024, 0.018, 0.012], roughness: 0.05 },
            ]
        },
    },
    Preset {
        name: "leather",
        roughness: 0.55,
        metalness: 0.0,
        sheen: 0.1,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Grain { scale: 0.003, depth: 0.00025 },
                Layer::Variation { scale: 0.05, strength: 0.1, roughness: 0.08 },
                Layer::Seams { width: 0.0015, depth: 0.0006 },
                Layer::EdgeWear { radius: 0.01, strength: 0.5, color: None, roughness: -0.1 },
                Layer::Grime { strength: 0.45, color: [0.02, 0.015, 0.01], roughness: 0.1 },
            ]
        },
    },
    Preset {
        name: "suede",
        roughness: 0.92,
        metalness: 0.0,
        sheen: 0.45,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Grain { scale: 0.0015, depth: 0.00008 },
                Layer::Variation { scale: 0.03, strength: 0.12, roughness: 0.05 },
                Layer::Grime { strength: 0.4, color: [0.02, 0.015, 0.01], roughness: 0.05 },
            ]
        },
    },
    Preset {
        name: "rubber",
        roughness: 0.8,
        metalness: 0.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Grain { scale: 0.002, depth: 0.0001 },
                Layer::Variation { scale: 0.05, strength: 0.05, roughness: 0.05 },
                Layer::Grime { strength: 0.5, color: [0.03, 0.025, 0.02], roughness: 0.1 },
            ]
        },
    },
    Preset {
        name: "rope",
        roughness: 0.9,
        metalness: 0.0,
        sheen: 0.2,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Weave { scale: 0.006, depth: 0.0012, angle: 0.0, twill: true },
                Layer::Variation { scale: 0.03, strength: 0.1, roughness: 0.05 },
                Layer::Grime { strength: 0.4, color: [0.03, 0.022, 0.014], roughness: 0.05 },
            ]
        },
    },
    Preset {
        name: "wood",
        roughness: 0.7,
        metalness: 0.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Brushed { scale: 0.003, strength: 0.6, angle: 0.0 },
                Layer::Variation { scale: 0.08, strength: 0.15, roughness: 0.08 },
                Layer::EdgeWear { radius: 0.01, strength: 0.4, color: None, roughness: -0.1 },
                Layer::Grime { strength: 0.4, color: [0.03, 0.02, 0.012], roughness: 0.1 },
            ]
        },
    },
    Preset {
        name: "lacquer",
        roughness: 0.22,
        metalness: 0.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            vec![
                Layer::Variation { scale: 0.05, strength: 0.04, roughness: 0.04 },
                Layer::Scratches { scale: 0.025, strength: 0.3, width: 0.0003 },
                Layer::EdgeWear { radius: 0.008, strength: 0.6, color: None, roughness: 0.25 },
                Layer::Grime { strength: 0.35, color: [0.02, 0.015, 0.01], roughness: 0.25 },
            ]
        },
    },
    Preset {
        name: "steel",
        roughness: 0.32,
        metalness: 1.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || metal(0.5, 0.5, 0.6),
    },
    Preset {
        name: "iron",
        roughness: 0.55,
        metalness: 1.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || {
            let mut l = metal(0.2, 0.4, 0.7);
            l.push(Layer::Variation { scale: 0.02, strength: 0.15, roughness: 0.15 });
            l
        },
    },
    Preset {
        name: "brass",
        roughness: 0.3,
        metalness: 1.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || metal(0.35, 0.4, 0.7),
    },
    Preset {
        name: "bronze",
        roughness: 0.4,
        metalness: 1.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || metal(0.25, 0.4, 0.7),
    },
    Preset {
        name: "gold",
        roughness: 0.22,
        metalness: 1.0,
        sheen: 0.0,
        subsurface: 0.0,
        anisotropy: 0.0,
        layers: || metal(0.2, 0.3, 0.5),
    },
    Preset {
        name: "skin",
        roughness: 0.55,
        metalness: 0.0,
        sheen: 0.0,
        subsurface: 0.7,
        anisotropy: 0.0,
        layers: || vec![Layer::Variation { scale: 0.03, strength: 0.05, roughness: 0.05 }],
    },
    Preset {
        name: "hair",
        roughness: 0.45,
        metalness: 0.0,
        sheen: 0.0,
        subsurface: 0.1,
        anisotropy: 0.8,
        layers: || {
            vec![
                Layer::Brushed { scale: 0.0012, strength: 0.6, angle: 0.0 },
                Layer::Variation { scale: 0.03, strength: 0.1, roughness: 0.05 },
            ]
        },
    },
];

/// A preset by name.
pub fn preset(name: &str) -> Result<Preset, String> {
    PRESETS.iter().find(|p| p.name == name).copied().ok_or_else(|| {
        let known: Vec<_> = PRESETS.iter().map(|p| p.name).collect();
        format!("unknown preset `{name}` (known: {})", known.join(", "))
    })
}

// ---- part frames: coordinates on a part's surface -----------------------------------------------

/// A part's axis and wrap, for patterns that follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The axis starts here (one end of the part) ...
    pub origin: V3,
    /// ... and runs this way (unit) for `length` metres.
    pub axis: V3,
    pub length: f32,
    /// Typical distance of the surface from the axis.
    pub radius: f32,
    /// Where the wrap angle is 0 (unit, across the axis; the wrap closes opposite it), and
    /// `axis × reference`.
    pub reference: V3,
    pub side: V3,
}

impl Frame {
    pub fn of(part: &Part, skeleton: &Skeleton) -> Frame {
        let (pivot, _) = part.shape.bounding_sphere();
        let bone_axis = || {
            let at = skeleton.bones[part.bone].at;
            skeleton
                .bones
                .iter()
                .find(|b| b.parent == Some(part.bone))
                .map(|child| (child.at - at).normalize())
                .filter(|d| *d != V3::ZERO)
                .unwrap_or(V3::Y)
        };
        let (origin, axis, length, radius) = match part.shape {
            Shape::RoundCone { a, b, ra, rb } => ((a), (b - a).normalize(), (b - a).length(), (ra + rb) * 0.5),
            Shape::Cylinder { a, b, r, .. } => (a, (b - a).normalize(), (b - a).length(), r),
            Shape::Sphere { c, r } => {
                let axis = bone_axis();
                (c - axis * r, axis, 2.0 * r, r)
            }
            Shape::Ellipsoid { c, r } => {
                let axis = bone_axis();
                let extent = r.mul_elem(axis).length();
                (c - axis * extent, axis, 2.0 * extent, (r.x + r.y + r.z) / 3.0)
            }
            Shape::Box { c, half, .. } => {
                let axis = bone_axis();
                let extent = axis.abs().dot(half);
                (c - axis * extent, axis, 2.0 * extent, (half.x + half.y + half.z) / 3.0)
            }
            Shape::Torus { c, major, minor } => (c - V3::Y * minor, V3::Y, 2.0 * minor, major),
        };
        let axis = if axis == V3::ZERO { V3::Y } else { axis };
        let (origin, axis) = (part.rotation.rotate(origin - pivot) + pivot, part.rotation.rotate(axis));
        let pick = |v: V3| v - axis * v.dot(axis);
        let reference = if pick(V3::Z).length() > 0.3 { pick(V3::Z).normalize() } else { pick(V3::Y).normalize() };
        Frame {
            origin,
            axis,
            length: length.max(1e-4),
            radius: radius.max(1e-3),
            reference,
            side: axis.cross(reference),
        }
    }

    /// Surface coordinates at `p` (normal `n`): `[along the axis, around it]` in metres, and
    /// their gradients. Where the surface faces along the axis (end caps), a planar projection.
    pub fn coords(&self, p: V3, n: V3) -> ([f32; 2], V3, V3) {
        let q = p - self.origin;
        let along = q.dot(self.axis);
        let radial = q - self.axis * along;
        let rho = radial.length();
        if n.dot(self.axis).abs() > 0.8 || rho < 1e-4 {
            return ([q.dot(self.reference), q.dot(self.side)], self.reference, self.side);
        }
        let angle = radial.dot(self.side).atan2(radial.dot(self.reference));
        let around = self.axis.cross(radial / rho) * (self.radius / rho);
        ([along, self.radius * angle], self.axis, around)
    }
}

/// Compression folds of a part near its ends (its joints): rings across the axis, broken up.
pub fn fold_height(frame: &Frame, p: V3, spacing: f32, depth: f32, reach: f32) -> f32 {
    let along = (p - frame.origin).dot(frame.axis);
    let near = |x: f32| (-(x / reach) * (x / reach)).exp();
    let weight = near(along.max(0.0)).max(near((frame.length - along).max(0.0)));
    if weight < 1e-3 {
        return 0.0;
    }
    let phase = along / spacing + 0.6 * noise3(p / (spacing * 2.0));
    let ridge = 0.5 + 0.5 * (std::f32::consts::TAU * phase).cos();
    let amount = smoothstep(-0.35, 0.45, noise3(p / (spacing * 1.3) + V3::splat(17.0)));
    depth * weight * amount * (ridge * ridge - 0.3)
}

// ---- noise ----------------------------------------------------------------------------------------

fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= seed.wrapping_mul(0x1656_67b1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

fn unit_hash(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    (hash(x, y, z, seed) >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise, -1..1.
pub fn noise3(p: V3) -> f32 {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty, tz) = (s(p.x - fx), s(p.y - fy), s(p.z - fz));
    let v = |dx, dy, dz| unit_hash(ix + dx, iy + dy, iz + dz, 7);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(v(0, 0, 0), v(1, 0, 0), tx);
    let x10 = lerp(v(0, 1, 0), v(1, 1, 0), tx);
    let x01 = lerp(v(0, 0, 1), v(1, 0, 1), tx);
    let x11 = lerp(v(0, 1, 1), v(1, 1, 1), tx);
    lerp(lerp(x00, x10, ty), lerp(x01, x11, ty), tz) * 2.0 - 1.0
}

fn fbm3(p: V3, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut q) = (0.0, 0.5, p);
    for i in 0..octaves {
        sum += amp * noise3(q + V3::splat(i as f32 * 31.7));
        amp *= 0.5;
        q = q * 2.03;
    }
    sum
}

fn noise2(x: f32, y: f32) -> f32 {
    noise3(V3::new(x, y, 0.5))
}

/// Distances to the nearest and second-nearest feature point of a jittered grid (cell 1).
fn cells3(p: V3) -> (f32, f32) {
    let c = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
    let (mut f1, mut f2) = (9.0f32, 9.0f32);
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y, z) = (c[0] + dx, c[1] + dy, c[2] + dz);
                let f = V3::new(
                    x as f32 + unit_hash(x, y, z, 1),
                    y as f32 + unit_hash(x, y, z, 2),
                    z as f32 + unit_hash(x, y, z, 3),
                );
                let d = (p - f).length();
                if d < f1 {
                    f2 = f1;
                    f1 = d;
                } else if d < f2 {
                    f2 = d;
                }
            }
        }
    }
    (f1, f2)
}

// ---- seams --------------------------------------------------------------------------------------

/// How far from a seam its layers reach.
pub const SEAM_REACH: f32 = 0.02;

#[derive(Clone, Copy, Debug)]
struct Segment {
    a: V3,
    b: V3,
    /// Arc length along its chain at `a` and `b`.
    ta: f32,
    tb: f32,
    /// The materials on its two sides (equal for a boundary between parts of one material).
    materials: (u8, u8),
}

/// Seam lines of a mesh, with arc length along them, for stitches.
pub(crate) struct Seams {
    segments: Vec<Segment>,
    grid: HashMap<[i32; 3], Vec<u32>>,
}

/// Where the nearest seam is from a point.
#[derive(Clone, Copy, Debug)]
struct SeamHit {
    distance: f32,
    along: f32,
    /// Unit directions: away from the seam, and along it.
    away: V3,
    tangent: V3,
}

impl Seams {
    /// Seams of a triangle mesh: edges between triangles of different materials, and (where
    /// `dominant` gives SDF vertices their parts) lines where one part's surface gives way to
    /// another's within a material.
    pub(crate) fn new(
        positions: &[V3],
        materials: &[u8],
        triangles: &[[u32; 3]],
        field: &Field,
        dominant: &[usize],
    ) -> Seams {
        let mut raw: Vec<(V3, V3, (u8, u8))> = Vec::new();
        // Material boundaries: an edge (by position) with exactly two triangles, of two materials.
        let mut edges: BTreeMap<([i64; 3], [i64; 3]), Vec<u8>> = BTreeMap::new();
        for t in triangles {
            let m = materials[t[0] as usize];
            for k in 0..3 {
                let (a, b) = (
                    weld_key(positions[t[k] as usize].to_array()),
                    weld_key(positions[t[(k + 1) % 3] as usize].to_array()),
                );
                if a != b {
                    edges.entry((a.min(b), a.max(b))).or_default().push(m);
                }
            }
        }
        for ((a, b), ms) in &edges {
            if ms.len() == 2 && ms[0] != ms[1] {
                let p = |q: &[i64; 3]| V3::new(q[0] as f32, q[1] as f32, q[2] as f32) * 1.0e-5;
                raw.push((p(a), p(b), (ms[0].min(ms[1]), ms[0].max(ms[1]))));
            }
        }
        // Part boundaries within a material (SDF vertices: `dominant` < usize::MAX).
        let crossing = |u: u32, v: u32| -> V3 {
            let (u, v) = (u.min(v), u.max(v));
            let (pu, pv) = (positions[u as usize], positions[v as usize]);
            let (a, b) = (&field.prims[dominant[u as usize]], &field.prims[dominant[v as usize]]);
            let fu = a.eval(pu) - b.eval(pu);
            let fv = a.eval(pv) - b.eval(pv);
            let t = if (fu - fv).abs() > 1e-9 { (fu / (fu - fv)).clamp(0.0, 1.0) } else { 0.5 };
            pu.lerp(pv, t)
        };
        for t in triangles {
            let d = t.map(|i| dominant[i as usize]);
            let m = t.map(|i| materials[i as usize]);
            if d.contains(&usize::MAX) || m[0] != m[1] || m[1] != m[2] || (d[0] == d[1] && d[1] == d[2]) {
                continue;
            }
            if d[0] != d[1] && d[1] != d[2] && d[0] != d[2] {
                continue;
            }
            let ends: Vec<V3> =
                (0..3).filter(|&k| d[k] != d[(k + 1) % 3]).map(|k| crossing(t[k], t[(k + 1) % 3])).collect();
            if let [a, b] = ends[..]
                && (a - b).length() > 1e-6
            {
                raw.push((a, b, (m[0], m[0])));
            }
        }
        Seams::chain(raw)
    }

    /// Link segments into chains (by shared endpoints) and measure arc length along them.
    fn chain(raw: Vec<(V3, V3, (u8, u8))>) -> Seams {
        let mut at: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
        for (i, (a, b, _)) in raw.iter().enumerate() {
            at.entry(weld_key(a.to_array())).or_default().push(i);
            at.entry(weld_key(b.to_array())).or_default().push(i);
        }
        let mut done = vec![false; raw.len()];
        let mut segments = Vec::with_capacity(raw.len());
        let mut walk = |start: usize, from_a: bool, done: &mut Vec<bool>| {
            let (mut i, mut forward, mut t) = (start, from_a, 0.0f32);
            loop {
                done[i] = true;
                let (a, b, materials) = raw[i];
                let (a, b) = if forward { (a, b) } else { (b, a) };
                let length = (b - a).length();
                segments.push(Segment { a, b, ta: t, tb: t + length, materials });
                t += length;
                let next = at[&weld_key(b.to_array())].iter().copied().filter(|&j| !done[j]).collect::<Vec<_>>();
                if at[&weld_key(b.to_array())].len() != 2 || next.len() != 1 {
                    break;
                }
                i = next[0];
                forward = weld_key(raw[i].0.to_array()) == weld_key(b.to_array());
            }
        };
        // Open chains from their ends (and junctions) first, then closed loops.
        for (key, list) in &at {
            if list.len() != 2 {
                for &i in list {
                    if !done[i] {
                        walk(i, weld_key(raw[i].0.to_array()) == *key, &mut done);
                    }
                }
            }
        }
        for i in 0..raw.len() {
            if !done[i] {
                walk(i, true, &mut done);
            }
        }
        let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (i, s) in segments.iter().enumerate() {
            let lo = s.a.min(s.b) - V3::splat(SEAM_REACH);
            let hi = s.a.max(s.b) + V3::splat(SEAM_REACH);
            let (l, h) = (cell(lo), cell(hi));
            for z in l[2]..=h[2] {
                for y in l[1]..=h[1] {
                    for x in l[0]..=h[0] {
                        grid.entry([x, y, z]).or_default().push(i as u32);
                    }
                }
            }
        }
        Seams { segments, grid }
    }

    /// The nearest seam of material `m` within [`SEAM_REACH`] of `p`.
    fn nearest(&self, p: V3, m: u8) -> Option<SeamHit> {
        let list = self.grid.get(&cell(p))?;
        let mut best: Option<(f32, u32, V3, f32)> = None;
        for &i in list {
            let s = &self.segments[i as usize];
            if s.materials.0 != m && s.materials.1 != m {
                continue;
            }
            let ab = s.b - s.a;
            let l2 = ab.dot(ab).max(1e-12);
            let t = ((p - s.a).dot(ab) / l2).clamp(0.0, 1.0);
            let q = s.a + ab * t;
            let d = (p - q).length();
            if d < SEAM_REACH && best.is_none_or(|b| d < b.0) {
                best = Some((d, i, q, t));
            }
        }
        let (distance, i, q, t) = best?;
        let s = &self.segments[i as usize];
        Some(SeamHit {
            distance,
            along: s.ta + (s.tb - s.ta) * t,
            away: (p - q).normalize(),
            tangent: (s.b - s.a).normalize(),
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.segments.len()
    }
}

fn cell(p: V3) -> [i32; 3] {
    p.to_array().map(|c| (c / SEAM_REACH).floor() as i32)
}

// ---- baking -------------------------------------------------------------------------------------

/// The surface to bake detail on: per source vertex, and which triangles were unwrapped.
pub(crate) struct Surface<'a> {
    pub positions: &'a [V3],
    pub normals: &'a [V3],
    pub materials: &'a [u8],
    /// The vertex lies on the SDF surface (else on an imported mesh).
    pub sdf: &'a [bool],
    /// What the meshes cast on the vertex (1 open; the SDF surface's comes from the field).
    pub occlusion: &'a [f32],
    /// Unwrapped triangles (source vertex indices), as given to [`crate::unwrap::unwrap`].
    pub triangles: &'a [[u32; 3]],
}

/// How many times a mesh's curvature is smoothed over its neighbours: a dense mesh's millimetre
/// creases would otherwise wear like edges, where the field's (measured [`CURVATURE_STEP`]
/// apart) sees the form they lie on.
const CURVATURE_SMOOTHING: usize = 4;
/// How many times the occlusion a mesh casts on itself is smoothed over its neighbours.
const OCCLUSION_SMOOTHING: usize = 3;

/// Curvature of the imported meshes' unwrapped surface at each of its vertices (1/m, the sum of
/// the principal curvatures as the field's Laplacian measures it on SDF surfaces; 0 on those):
/// the normal curvature along every edge, averaged over the edges meeting at a point (welded,
/// so a seam between charts or materials does not break it), then smoothed over the neighbours
/// ([`CURVATURE_SMOOTHING`]), as the field's is over its few millimetres; and the occlusion the
/// meshes cast on it, smoothed the same way ([`OCCLUSION_SMOOTHING`]).
fn mesh_surface(surface: &Surface) -> (Vec<f32>, Vec<f32>) {
    let n = surface.positions.len();
    let mut weld: HashMap<[i64; 3], usize> = HashMap::new();
    let point: Vec<usize> = (0..n)
        .map(|i| {
            let next = weld.len();
            *weld.entry(weld_key(surface.positions[i].to_array())).or_insert(next)
        })
        .collect();
    let mut sum = vec![0.0f32; weld.len()];
    let mut count = vec![0u32; weld.len()];
    let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); weld.len()];
    for t in surface.triangles {
        if t.iter().any(|&i| surface.sdf[i as usize]) {
            continue;
        }
        for k in 0..3 {
            let (i, j) = (t[k] as usize, t[(k + 1) % 3] as usize);
            let d = surface.positions[i] - surface.positions[j];
            let l2 = d.dot(d);
            if l2 < 1e-12 {
                continue;
            }
            let kappa = (surface.normals[i] - surface.normals[j]).dot(d) / l2;
            for (a, b) in [(point[i], point[j]), (point[j], point[i])] {
                sum[a] += kappa;
                count[a] += 1;
                neighbours[a].push(b);
            }
        }
    }
    let smoothed = |mut values: Vec<f32>, passes: usize| {
        for _ in 0..passes {
            values = (0..values.len())
                .map(|a| {
                    if neighbours[a].is_empty() {
                        return values[a];
                    }
                    let around = neighbours[a].iter().map(|&b| values[b]).sum::<f32>() / neighbours[a].len() as f32;
                    0.5 * values[a] + 0.5 * around
                })
                .collect();
        }
        values
    };
    let curvature =
        smoothed(sum.iter().zip(&count).map(|(&s, &c)| if c > 0 { 2.0 * s / c as f32 } else { 0.0 }).collect(), CURVATURE_SMOOTHING);
    // The occlusion rays found per vertex, smoothed too: a few dozen rays a vertex are noisy, and
    // a mesh's triangles are large enough to show it.
    let mut occlusion = vec![0.0f32; weld.len()];
    let mut seen = vec![0u32; weld.len()];
    for i in 0..n {
        occlusion[point[i]] += surface.occlusion[i];
        seen[point[i]] += 1;
    }
    occlusion.iter_mut().zip(&seen).for_each(|(o, &k)| *o /= k.max(1) as f32);
    let occlusion = smoothed(occlusion, OCCLUSION_SMOOTHING);
    let per_vertex = |values: &[f32], sdf: f32| (0..n).map(|i| if surface.sdf[i] { sdf } else { values[point[i]] }).collect();
    (per_vertex(&curvature, 0.0), per_vertex(&occlusion, 1.0))
}

/// Everything a texel's layers see.
struct Texel {
    p: V3,
    /// Detailed surface normal before layer heights (field gradient, or the mesh normal).
    n: V3,
    /// Tangent-plane basis at `p`.
    t: V3,
    b: V3,
    sdf: bool,
    frame: Option<Frame>,
    coords: ([f32; 2], V3, V3),
    seam: Option<SeamHit>,
    /// Mean curvature (1/m; positive convex) and ambient occlusion (1 open).
    curvature: f32,
    ao: f32,
    /// Texel size in metres.
    texel: f32,
}

/// Colour (linear), roughness and metalness of a texel, as layers change them.
struct Look {
    color: [f32; 3],
    roughness: f32,
    metalness: f32,
}

fn rotate(c: [f32; 2], angle: f32) -> [f32; 2] {
    if angle == 0.0 {
        return c;
    }
    let (s, k) = angle.sin_cos();
    [c[0] * k - c[1] * s, c[0] * s + c[1] * k]
}

/// How much of a pattern with features `size` metres across survives a texel (fades out below
/// two texels per feature rather than aliasing).
fn resolvable(size: f32, texel: f32) -> f32 {
    smoothstep(1.2, 2.5, size / texel)
}

/// The layers' height at `x.p + d` (`d` in the tangent plane, small).
fn height(layers: &[&Layer], x: &Texel, d: V3) -> f32 {
    let mut h = 0.0;
    let coords = || {
        let (c, gu, gv) = x.coords;
        [c[0] + gu.dot(d), c[1] + gv.dot(d)]
    };
    for layer in layers {
        h += match **layer {
            Layer::Weave { scale, depth, angle, twill } => {
                let [u, v] = rotate(coords(), angle);
                let (u, v) = (u / scale, v / scale);
                let thread = |t: f32| {
                    let f = t - t.floor() - 0.5;
                    (1.0 - 4.0 * f * f).max(0.0).sqrt()
                };
                let lift = |s: f32| 0.5 + 0.5 * (std::f32::consts::PI * s).cos();
                let shift = if twill { v.floor() } else { 0.0 };
                let warp = thread(v) * lift(u + shift + v.floor());
                let weft = thread(u) * lift(v + shift + u.floor() + 1.0);
                depth * warp.max(weft) * resolvable(scale, x.texel)
            }
            Layer::Knit { scale, depth, angle } => {
                let [u, v] = rotate(coords(), angle);
                let column = v / scale;
                let across = column - column.floor() - 0.5;
                let row = u / (scale * 0.75) + across.abs() * 1.4;
                let loop_ = 0.5 + 0.5 * (std::f32::consts::TAU * row).cos();
                let bulge = (1.0 - 4.0 * across * across).max(0.0).sqrt();
                depth * bulge * (0.55 + 0.45 * loop_) * resolvable(scale * 0.5, x.texel)
            }
            Layer::Grain { scale, depth } => {
                let (f1, f2) = cells3((x.p + d) / scale);
                let crease = smoothstep(0.0, 0.18, f2 - f1);
                let pebble = (1.0 - f1).clamp(0.0, 1.0);
                depth * (crease * 0.7 + pebble * 0.3 - 0.6) * resolvable(scale * 0.5, x.texel)
            }
            Layer::Wrinkles { scale, depth, angle } => {
                let [u, v] = rotate(coords(), angle);
                let n = noise2(u / (scale * 3.0), v / scale);
                let ridged = 1.0 - n.abs();
                depth * (ridged * ridged - 0.4) * resolvable(scale * 0.3, x.texel)
            }
            Layer::Brushed { scale, strength, angle } => {
                let [u, v] = rotate(coords(), angle);
                0.00004 * strength * noise2(u / (scale * 40.0), v / scale) * resolvable(scale, x.texel)
            }
            Layer::Scratches { scale, strength, width } => -0.00008 * strength * scratch(coords(), scale, width),
            Layer::Quilting { spacing, angle, depth, width } => {
                let c = coords();
                let line = |a: f32| {
                    let [u, _] = rotate(c, a);
                    let f = u / spacing;
                    (f - f.round()).abs() * spacing
                };
                let dist = line(angle).min(line(-angle));
                let groove = (-(dist / width) * (dist / width)).exp();
                let puff = smoothstep(0.0, spacing * 0.5, dist);
                depth * (puff * 0.6 - groove)
            }
            Layer::Stitches { spacing, inset, width, depth, .. } => match &x.seam {
                Some(s) => {
                    let off = s.distance + s.away.dot(d) - inset;
                    let along = s.along + s.tangent.dot(d);
                    stitch(off, along, spacing, width) * depth * resolvable(width, x.texel).max(0.4)
                }
                None => 0.0,
            },
            Layer::Seams { width, depth } => match &x.seam {
                Some(s) => {
                    let off = s.distance + s.away.dot(d);
                    let k = off / width;
                    depth * (0.35 * (-(k - 1.6) * (k - 1.6)).exp() - (-k * k).exp())
                }
                None => 0.0,
            },
            // Folds are real geometry on SDF parts (the field's normal has them already).
            Layer::Folds { spacing, depth, reach } => match (&x.frame, x.sdf) {
                (Some(f), false) => fold_height(f, x.p + d, spacing, depth, reach),
                _ => 0.0,
            },
            // Its cushions, standing off the stone where it grows.
            Layer::Moss { amount, facing, scale, depth, .. } => {
                let p = x.p + d;
                let cushion = 0.6 + 0.4 * fbm3(p / (scale * 0.12), 2);
                depth * moss_cover(x, p, amount, facing, scale) * cushion * resolvable(scale * 0.12, x.texel).max(0.5)
            }
            Layer::Variation { .. } | Layer::EdgeWear { .. } | Layer::Grime { .. } | Layer::Streaks { .. } => 0.0,
        };
    }
    h
}

/// 0..1: how much of the surface at `p` (the texel `x`'s, or a point beside it) moss covers:
/// where it faces up past `facing`, in patches `scale` across over `amount` of it, and most
/// where water lies (its hollows, what is sheltered) and least on its worn edges.
fn moss_cover(x: &Texel, p: V3, amount: f32, facing: f32, scale: f32) -> f32 {
    let up = smoothstep(facing - 0.25, facing + 0.35, x.n.y);
    let damp = 0.5 * smoothstep(5.0, 40.0, -x.curvature) + 0.35 * smoothstep(0.95, 0.6, x.ao);
    let bare = smoothstep(20.0, 80.0, x.curvature);
    // Broad patches, their edges broken into tufts and speckled with lichen.
    let patch = fbm3(p / scale, 4) + 0.3 * fbm3(p / (scale * 0.25) + V3::splat(9.1), 3);
    let threshold = 0.4 - 0.9 * amount - 0.45 * damp;
    let grown = smoothstep(threshold - 0.05, threshold + 0.3, patch);
    let speckle = smoothstep(0.35, 0.6, fbm3(p / (scale * 0.08) + V3::splat(4.4), 2)) * 0.35;
    ((up.max(damp * 0.6 * up.max(0.3)) * grown).max(speckle * up) * (1.0 - bare)).clamp(0.0, 1.0)
}

/// 0..1: how dark the runs of rain water are at `p` on the texel `x` (see `streaks`): on what
/// faces sideways or under, in thin runs `scale` wide stretched `length` down it, in bands.
fn streak_cover(x: &Texel, p: V3, scale: f32, length: f32) -> f32 {
    let sideways = 1.0 - smoothstep(0.35, 0.75, x.n.y);
    // Runs: ridged noise across the fall, smooth along it; their wetness fades and comes back
    // down each run, and broad bands of the face run more than others.
    let q = V3::new(p.x / scale, p.y / length, p.z / scale);
    let run = 1.0 - noise3(q).abs();
    let thin = smoothstep(0.55, 0.92, run * run);
    let along = 0.55 + 0.45 * noise3(V3::new(p.x / (scale * 4.0), p.y / (length * 0.35), p.z / (scale * 4.0)) + V3::splat(3.3));
    let band = smoothstep(-0.25, 0.45, fbm3(V3::new(p.x / (scale * 14.0), p.y / (length * 2.0), p.z / (scale * 14.0)) + V3::splat(7.7), 2));
    (sideways * thin * along * band).clamp(0.0, 1.0)
}

/// A raised stitch: `off` metres across the stitch line, `along` metres along it.
fn stitch(off: f32, along: f32, spacing: f32, width: f32) -> f32 {
    let across = 1.0 - (2.0 * off / width).powi(2);
    if across <= 0.0 {
        return 0.0;
    }
    let f = along / spacing;
    let f = f - f.floor();
    // A dash over 65% of each stitch, rounded ends.
    let dash = smoothstep(0.0, 0.12, f) * (1.0 - smoothstep(0.53, 0.65, f));
    across.sqrt() * dash
}

/// 0..1: how much of a scratch passes here.
fn scratch(c: [f32; 2], scale: f32, width: f32) -> f32 {
    let (cu, cv) = ((c[0] / scale).floor() as i32, (c[1] / scale).floor() as i32);
    let mut best = 0.0f32;
    for dv in -1..=1 {
        for du in -1..=1 {
            let (i, j) = (cu + du, cv + dv);
            for k in 0..2u32 {
                if unit_hash(i, j, k as i32, 11) > 0.6 {
                    continue;
                }
                let centre = [
                    (i as f32 + unit_hash(i, j, k as i32, 12)) * scale,
                    (j as f32 + unit_hash(i, j, k as i32, 13)) * scale,
                ];
                let a = unit_hash(i, j, k as i32, 14) * std::f32::consts::PI;
                let half = scale * (0.3 + 0.6 * unit_hash(i, j, k as i32, 15));
                let (dir_u, dir_v) = (a.cos(), a.sin());
                let (pu, pv) = (c[0] - centre[0], c[1] - centre[1]);
                let t = (pu * dir_u + pv * dir_v).clamp(-half, half);
                let d = ((pu - dir_u * t).powi(2) + (pv - dir_v * t).powi(2)).sqrt();
                let taper = 1.0 - (t / half).abs();
                best = best.max((1.0 - d / width).clamp(0.0, 1.0) * taper);
            }
        }
    }
    best
}

/// What the colour / roughness / metalness layers do to a texel.
fn look(layers: &[&Layer], x: &Texel, material: &Material) -> Look {
    let mut l = Look { color: material.color, roughness: material.roughness, metalness: material.metalness };
    let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t);
    let (c, _, _) = x.coords;
    for layer in layers {
        match **layer {
            Layer::Variation { scale, strength, roughness } => {
                let n = fbm3(x.p / scale, 3);
                let k = 1.0 + strength * n * 1.6;
                l.color = l.color.map(|v| v * k);
                l.roughness += roughness * fbm3(x.p / scale + V3::splat(5.3), 2) * 1.6;
            }
            Layer::Brushed { scale, strength, angle } => {
                let [u, v] = rotate(c, angle);
                let n =
                    noise2(u / (scale * 40.0), v / scale) * 0.6 + noise2(u / (scale * 90.0), v / (scale * 3.0)) * 0.4;
                l.roughness += 0.12 * strength * n;
                l.color = l.color.map(|v| v * (1.0 + 0.05 * strength * n));
            }
            Layer::Scratches { scale, strength, width } => {
                let s = scratch(c, scale, width.max(x.texel * 0.6)) * (width / x.texel).clamp(0.35, 1.0);
                if l.metalness > 0.5 {
                    l.roughness -= 0.2 * strength * s;
                    l.color = l.color.map(|v| v * (1.0 + 0.25 * strength * s));
                } else {
                    l.roughness += 0.25 * strength * s;
                    l.color = l.color.map(|v| v * (1.0 + 0.5 * strength * s));
                }
            }
            Layer::EdgeWear { radius, strength, color, roughness } => {
                let edge = smoothstep(0.4 / radius, 1.4 / radius, x.curvature);
                let breakup = smoothstep(-0.35, 0.35, fbm3(x.p / 0.012, 3) + 0.25);
                let w = (edge * breakup * strength).clamp(0.0, 1.0);
                let target = color.unwrap_or(l.color.map(|v| (v * 1.9 + 0.03).min(1.0)));
                l.color = mix3(l.color, target, w);
                l.roughness += roughness * w;
            }
            Layer::Grime { strength, color, roughness } => {
                let cavity = smoothstep(10.0, 60.0, -x.curvature);
                let occluded = smoothstep(0.92, 0.45, x.ao);
                let breakup = 0.55 + 0.45 * fbm3(x.p / 0.03, 3);
                let w = (cavity.max(occluded) * breakup * strength).clamp(0.0, 1.0);
                l.color = mix3(l.color, color, w * 0.85);
                l.roughness += roughness * w;
            }
            Layer::Stitches { spacing, inset, width, color, .. } => {
                if let Some(s) = &x.seam {
                    let w = stitch(s.distance - inset, s.along, spacing, width.max(x.texel * 0.8));
                    let thread = color.unwrap_or(l.color.map(|v| (v * 1.35 + 0.01).min(1.0)));
                    l.color = mix3(l.color, thread, w);
                    l.roughness += 0.05 * w;
                }
            }
            Layer::Seams { width, .. } => {
                if let Some(s) = &x.seam {
                    let k = s.distance / width;
                    let shade = 1.0 - 0.3 * (-k * k).exp();
                    l.color = l.color.map(|v| v * shade);
                }
            }
            Layer::Quilting { spacing, angle, width, .. } => {
                let line = |a: f32| {
                    let [u, _] = rotate(c, a);
                    let f = u / spacing;
                    (f - f.round()).abs() * spacing
                };
                let dist = line(angle).min(line(-angle));
                let shade = 1.0 - 0.2 * (-(dist / width) * (dist / width)).exp();
                l.color = l.color.map(|v| v * shade);
            }
            Layer::Weave { scale, .. } | Layer::Knit { scale, .. } => {
                // Valleys between threads are a little darker.
                let h = height(&[layer], x, V3::ZERO);
                let depth = match **layer {
                    Layer::Weave { depth, .. } | Layer::Knit { depth, .. } => depth,
                    _ => 1.0,
                };
                let shade = 0.88 + 0.12 * (h / depth.abs().max(1e-6)).clamp(0.0, 1.0);
                let fade = resolvable(scale, x.texel);
                l.color = l.color.map(|v| v * (1.0 + (shade - 1.0) * fade));
            }
            Layer::Moss { color, amount, facing, scale, .. } => {
                let w = moss_cover(x, x.p, amount, facing, scale);
                // Greener and lighter in its tufts, darker where it is thick and wet.
                let tuft = 0.8 + 0.4 * fbm3(x.p / (scale * 0.15) + V3::splat(2.2), 2);
                let moss = color.map(|v| (v * tuft).min(1.0));
                l.color = mix3(l.color, moss, w);
                l.roughness += (0.97 - l.roughness) * w;
                l.metalness *= 1.0 - w;
            }
            Layer::Streaks { color, strength, scale, length } => {
                let w = streak_cover(x, x.p, scale, length) * strength;
                l.color = mix3(l.color, color, w * 0.8);
                l.roughness -= 0.1 * w;
            }
            Layer::Grain { .. } | Layer::Wrinkles { .. } | Layer::Folds { .. } => {}
        }
    }
    l.roughness = l.roughness.clamp(0.02, 1.0);
    l.metalness = l.metalness.clamp(0.0, 1.0);
    l
}

/// A texel's three maps.
#[derive(Clone, Copy, Default)]
struct Out {
    base: [u8; 4],
    normal: [u8; 4],
    orm: [u8; 4],
}

/// One chart's region: its size with padding, and texels (row-major, `None` where nothing).
struct ChartTexels {
    region: RegionId,
    width: u32,
    texels: Vec<Option<Out>>,
}

/// Bake every chart of `unwrap` into `textures` at `regions` (one per chart) of `layout`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bake(
    model: &Model,
    field: &Field,
    surface: &Surface,
    unwrap: &Unwrap,
    texel: f32,
    settings: &Settings,
    layout: &AtlasLayout,
    regions: &[RegionId],
    textures: &mut Textures,
) -> (usize, usize) {
    let frames: Vec<Frame> = field.prims.iter().map(|p| Frame::of(&p.part, &model.skeleton)).collect();
    let dominant: Vec<usize> = surface
        .positions
        .iter()
        .zip(surface.sdf)
        .map(|(&p, &sdf)| if sdf { field.sample(p).dominant } else { usize::MAX })
        .collect();
    let dominant: Vec<usize> = dominant
        .iter()
        .map(|&d| if d < field.prims.len() && field.prims[d].part.op == Op::Add { d } else { usize::MAX })
        .collect();
    // Seams over the unwrapped surface (material edges are found where both sides are in it).
    let seams = Seams::new(surface.positions, surface.materials, surface.triangles, field, &dominant);
    let seam_count = seams.len();
    let (curvature, occlusion) = mesh_surface(surface);
    let job = Job { model, field, surface, unwrap, texel, settings, frames, seams, curvature, occlusion };

    let charts: Vec<usize> = (0..unwrap.charts.len()).collect();
    let results: Vec<ChartTexels> = run_parallel(&charts, |c| job.chart(c, regions[c]));
    let mut written = 0;
    for chart in results {
        let [ox, oy] = layout.origin(chart.region);
        let (x0, y0) = (ox - PADDING, oy - PADDING);
        for (i, t) in chart.texels.iter().enumerate() {
            let Some(t) = t else { continue };
            let (x, y) = (x0 + i as u32 % chart.width, y0 + i as u32 / chart.width);
            let at = ((y * textures.width + x) * 4) as usize;
            textures.base_color[at..at + 4].copy_from_slice(&t.base);
            textures.normal[at..at + 4].copy_from_slice(&t.normal);
            textures.orm[at..at + 4].copy_from_slice(&t.orm);
            written += 1;
        }
    }
    (written, seam_count)
}

/// `f` over `items`, on every core where there are threads; results in order either way.
pub(crate) fn run_parallel<T: Send>(items: &[usize], f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len().max(1));
        if threads > 1 {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let mut out: Vec<(usize, T)> = std::thread::scope(|s| {
                let workers: Vec<_> = (0..threads)
                    .map(|_| {
                        s.spawn(|| {
                            let mut mine = Vec::new();
                            loop {
                                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if i >= items.len() {
                                    break mine;
                                }
                                mine.push((i, f(items[i])));
                            }
                        })
                    })
                    .collect();
                workers.into_iter().flat_map(|w| w.join().expect("detail worker panicked")).collect()
            });
            out.sort_by_key(|(i, _)| *i);
            return out.into_iter().map(|(_, t)| t).collect();
        }
    }
    items.iter().map(|&i| f(i)).collect()
}

struct Job<'a> {
    model: &'a Model,
    field: &'a Field,
    surface: &'a Surface<'a>,
    unwrap: &'a Unwrap,
    texel: f32,
    settings: &'a Settings,
    frames: Vec<Frame>,
    seams: Seams,
    /// Per source vertex, the meshes' own curvature and occlusion ([`mesh_surface`]).
    curvature: Vec<f32>,
    occlusion: Vec<f32>,
}

/// Distances at which ambient occlusion probes the field along the normal, and their weights.
const AO_STEPS: [(f32, f32); 5] = [(0.004, 0.3), (0.01, 0.25), (0.02, 0.2), (0.035, 0.15), (0.055, 0.1)];
/// Step for the curvature estimate.
const CURVATURE_STEP: f32 = 0.003;

impl Job<'_> {
    fn chart(&self, c: usize, region: RegionId) -> ChartTexels {
        let chart = &self.unwrap.charts[c];
        let pad = PADDING as f32;
        let (w, h) = (chart.size[0] + 2 * PADDING, chart.size[1] + 2 * PADDING);
        // Which triangle each texel takes its surface from: the one it is most inside of.
        let mut owner: Vec<(f32, u32, [f32; 3])> = vec![(f32::MIN, u32::MAX, [0.0; 3]); (w * h) as usize];
        let mut lo = V3::splat(f32::MAX);
        let mut hi = V3::splat(f32::MIN);
        for &t in &chart.triangles {
            let tri = self.unwrap.triangles[t];
            let uv = tri.map(|i| {
                let v = self.unwrap.vertices[i as usize];
                [v.uv[0] + pad, v.uv[1] + pad]
            });
            for i in tri {
                let p = self.surface.positions[self.unwrap.vertices[i as usize].source as usize];
                lo = lo.min(p);
                hi = hi.max(p);
            }
            let area = (uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1]);
            if area.abs() < 1e-9 {
                continue;
            }
            let bx0 = (uv.iter().map(|q| q[0]).fold(f32::MAX, f32::min) - pad).floor().max(0.0) as u32;
            let by0 = (uv.iter().map(|q| q[1]).fold(f32::MAX, f32::min) - pad).floor().max(0.0) as u32;
            let bx1 = ((uv.iter().map(|q| q[0]).fold(f32::MIN, f32::max) + pad).ceil() as u32).min(w);
            let by1 = ((uv.iter().map(|q| q[1]).fold(f32::MIN, f32::max) + pad).ceil() as u32).min(h);
            for y in by0..by1 {
                for x in bx0..bx1 {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    // Barycentrics, and the distance (texels) inside the nearest edge.
                    let mut bary = [0.0f32; 3];
                    let mut inside = f32::MAX;
                    for k in 0..3 {
                        let (a, b) = (uv[(k + 1) % 3], uv[(k + 2) % 3]);
                        let e = ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / area;
                        bary[k] = e;
                        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt().max(1e-9);
                        inside = inside.min(e * area.abs() / len);
                    }
                    if inside < -pad {
                        continue;
                    }
                    let slot = &mut owner[(y * w + x) as usize];
                    if inside > slot.0 {
                        let clamped = bary.map(|b| b.max(0.0));
                        let sum = clamped.iter().sum::<f32>().max(1e-9);
                        *slot = (inside, t as u32, clamped.map(|b| b / sum));
                    }
                }
            }
        }
        let centre = (lo + hi) * 0.5;
        let candidates = self.field.candidates(centre, (hi - lo).length() * 0.5 + 0.08);
        let texels = owner
            .iter()
            .map(|&(_, t, bary)| (t != u32::MAX).then(|| self.texel(chart, t as usize, bary, &candidates)))
            .collect();
        ChartTexels { region, width: w, texels }
    }

    fn texel(&self, chart: &crate::unwrap::Chart, t: usize, bary: [f32; 3], candidates: &[usize]) -> Out {
        let tri = self.unwrap.triangles[t].map(|i| self.unwrap.vertices[i as usize].source as usize);
        let s = self.surface;
        let mesh_p = tri.iter().zip(bary).fold(V3::ZERO, |a, (&i, b)| a + s.positions[i] * b);
        let mesh_n = tri.iter().zip(bary).fold(V3::ZERO, |a, (&i, b)| a + s.normals[i] * b).normalize();
        let mesh_n = if mesh_n == V3::ZERO { chart.normal } else { mesh_n };
        let material = s.materials[tri[0]];
        let sdf = tri.iter().all(|&i| s.sdf[i]);
        let distance = |q: V3| self.field.with_candidates(q, candidates).distance;
        let gradient = |q: V3, h: f32| {
            // Tetrahedral differences: four samples.
            let k =
                [V3::new(1.0, -1.0, -1.0), V3::new(-1.0, -1.0, 1.0), V3::new(-1.0, 1.0, -1.0), V3::new(1.0, 1.0, 1.0)];
            k.iter().fold(V3::ZERO, |g, &d| g + d * distance(q + d * h)) / (4.0 * h)
        };
        let fine = (self.texel * 0.5).max(0.0003);

        // The true surface point and its normal.
        let (p, n) = if sdf {
            let mut p = mesh_p;
            for _ in 0..3 {
                let d = distance(p);
                if d.abs() < 1e-5 {
                    break;
                }
                let g = gradient(p, fine);
                let g2 = g.dot(g);
                if g2 < 1e-8 {
                    break;
                }
                p = p - g * (d / g2);
            }
            if (p - mesh_p).length() > 0.02 {
                p = mesh_p;
            }
            let n = gradient(p, fine).normalize();
            (p, if n == V3::ZERO || n.dot(mesh_n) < 0.0 { mesh_n } else { n })
        } else {
            (mesh_p, mesh_n)
        };

        // Who owns it: the deciding part (SDF), or the paint covering the mesh.
        let sample = self.field.with_candidates(p, candidates);
        let part = if sdf {
            Some(sample.dominant).filter(|&d| d < self.field.prims.len())
        } else {
            self.field.paint(p).map(|(_, part)| part)
        };
        let frame = part.map(|i| self.frames[i]);
        let tangent = (chart.u - n * chart.u.dot(n)).normalize();
        let tangent = if tangent == V3::ZERO { n.cross(V3::X).normalize() } else { tangent };
        let bitangent = n.cross(tangent);
        let coords = match &frame {
            Some(f) => f.coords(p, n),
            None => ([p.dot(chart.u), p.dot(chart.v)], chart.u, chart.v),
        };

        let curvature = if sdf {
            let h = CURVATURE_STEP;
            let d0 = distance(p);
            let mut lap = 0.0;
            for axis in [V3::X, V3::Y, V3::Z] {
                lap += distance(p + axis * h) + distance(p - axis * h) - 2.0 * d0;
            }
            lap / (h * h)
        } else {
            tri.iter().zip(bary).map(|(&i, b)| self.curvature[i] * b).sum()
        };
        let ao = if self.settings.ao > 0.0 {
            let base = if sdf { 0.0 } else { distance(p).max(0.0) };
            let mut occ = 0.0;
            for (step, weight) in AO_STEPS {
                let d = distance(p + n * step);
                occ += weight * ((step + base - d) / step).max(0.0);
            }
            // On a mesh, also what the meshes cast on it.
            let own: f32 = if sdf { 1.0 } else { tri.iter().zip(bary).map(|(&i, b)| self.occlusion[i] * b).sum() };
            ((1.0 - occ * self.settings.ao) * own).clamp(0.0, 1.0)
        } else {
            1.0
        };

        let material_def = &self.model.materials[material as usize];
        let mut layers: Vec<&Layer> = material_def.detail.iter().collect();
        if let Some(i) = part
            && self.field.prims[i].part.material == Some(material)
        {
            layers.extend(self.field.prims[i].part.detail.iter());
        }
        let seam = if layers.iter().any(|l| matches!(l, Layer::Stitches { .. } | Layer::Seams { .. })) {
            self.seams.nearest(p, material).map(|mut hit| {
                // Directions in the tangent plane.
                hit.away = (hit.away - n * hit.away.dot(n)).normalize();
                hit.tangent = (hit.tangent - n * hit.tangent.dot(n)).normalize();
                hit
            })
        } else {
            None
        };
        let x = Texel { p, n, t: tangent, b: bitangent, sdf, frame, coords, seam, curvature, ao, texel: self.texel };

        // Detail normal: the layers' height gradient, averaged over four points of the texel.
        let mut detailed = x.n;
        if layers.iter().any(|l| !matches!(l, Layer::Variation { .. } | Layer::EdgeWear { .. } | Layer::Grime { .. })) {
            let e = self.texel * 0.3;
            let mut g = [0.0f32; 2];
            for (su, sv) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                let o = x.t * (su * self.texel) + x.b * (sv * self.texel);
                g[0] += (height(&layers, &x, o + x.t * e) - height(&layers, &x, o - x.t * e)) / (2.0 * e);
                g[1] += (height(&layers, &x, o + x.b * e) - height(&layers, &x, o - x.b * e)) / (2.0 * e);
            }
            detailed = (x.n - x.t * (g[0] * 0.25) - x.b * (g[1] * 0.25)).normalize();
        }

        // In the frame the renderer rebuilds: interpolated vertex normal, chart tangent, w = 1.
        let tn = (chart.u - mesh_n * chart.u.dot(mesh_n)).normalize();
        let tn = if tn == V3::ZERO { mesh_n.cross(V3::X).normalize() } else { tn };
        let bn = mesh_n.cross(tn);
        let local = V3::new(detailed.dot(tn), detailed.dot(bn), detailed.dot(mesh_n).max(0.05)).normalize();
        let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;

        let l = look(&layers, &x, material_def);
        let base = std::array::from_fn(|c| {
            if c == 3 { 255 } else { linear_to_srgb8(l.color[c] / material_def.color[c].max(1e-3) / COLOR_RANGE) }
        });
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Out {
            base,
            normal: [enc(local.x), enc(local.y), enc(local.z), 255],
            orm: [q(x.ao), q(l.roughness), q(l.metalness), q(material_def.subsurface)],
        }
    }
}
