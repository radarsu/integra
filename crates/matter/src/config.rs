//! What a level's matter is like, as data: the voxel size, how deep the ground can be dug, the
//! materials, what the ground is made of by zone, healing, and the shapes stamped into it.
//!
//! ```json
//! { "voxel": 0.25, "depth": 3.0, "soil_depth": 1.0, "deep": "rock",
//!   "ground": { "default": "soil", "zones": { "cliff": "rock", "shore": "sand" } },
//!   "materials": [
//!     { "name": "soil", "resistance": 0.15, "color": [0.32, 0.24, 0.16], "look": "soil", "dust": 0.6 },
//!     { "name": "rock", "resistance": 0.55, "color": [0.42, 0.41, 0.4], "look": "rock", "debris": 0.4 } ],
//!   "heal": { "after_secs": 240, "every_secs": 30, "step": 3 },
//!   "stamps": [ { "name": "tower", "material": "stone",
//!                 "shape": { "cylinder": { "base": [10, 0, 4], "radius": 4, "height": 18 } } } ] }
//! ```
//!
//! A stamp's shape is a `box` (`min`, `max`), a `sphere` (`center`, `radius`), an upright
//! `cylinder` (`base`, `radius`, `height`), a `capsule` (`a`, `b`, `radius`) or an upright `slab`
//! along a line any way round (`a` and `b` its top's ends, `radius` across, `bottom`:
//! [`Shape::Slab`]). A stamp with a `material` fills its shape; one that is a `cut` empties it.
//!
//! A material may be `"unseen": true`: solid like any other, but drawn as nothing
//! ([`crate::mesh`] leaves it out), for matter something else draws over it (the carved body of a
//! colossus, drawn by its model: the smooth volume bodies stand on and run up).

use std::collections::BTreeMap;

use integra_kernel::math::Vec3;
use integra_kernel::serde::Deserialize;
use integra_kernel::serde_json;
use integra_math::hash::Fnv64;

use crate::shape::Shape;
use crate::{BEDROCK, MATERIALS};

/// One kind of matter. Index 0 is always bedrock, which nothing digs; a config's materials are
/// 1 onwards, in the order it lists them.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    /// What it takes to dig: a carve of strength `s` removes it where `s` (falling off towards the
    /// carve's edge) is at least this. Infinite: never (bedrock).
    pub resistance: f32,
    /// Linear RGB and roughness: how it is drawn.
    pub color: [f32; 3],
    pub roughness: f32,
    /// The surface the ground shader draws it as ([`Look`]).
    pub look: Look,
    /// How worn smooth it is by feet, 0..1 (`"wear"`; default 0): packed earth trodden into a
    /// way, its loose stones pressed in or kicked aside. Only [`Look::Earth`] shows it.
    pub wear: f32,
    /// Share of what is dug out of it that rises as dust.
    pub dust: f32,
    /// Share of what is dug out of it that flies as chunks (the game's debris).
    pub debris: f32,
    /// Whether it is loose (rubble, a heap): what can be picked up again.
    pub loose: bool,
    /// Whether it is drawn as nothing (see the module docs): solid, but never meshed.
    pub unseen: bool,
}

/// The surface a material is drawn as by the ground shader (`"look"` in a material; default
/// `plain`): what its colour is blended with, as `[rock, soil, grass]` weights ([`Look::weights`];
/// packed earth is a negative soil weight, as paving is a negative rock weight).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(crate = "integra_kernel::serde", rename_all = "lowercase")]
pub enum Look {
    /// Its colour alone (timber, plaster).
    #[default]
    Plain,
    /// Bare rock.
    Rock,
    /// Broken rock and earth, between the two.
    Gravel,
    /// Earth.
    Soil,
    /// Packed earth: fine gravel trodden into earth (a yard, a courtyard, a track), worn smoother
    /// by a material's `wear`.
    Earth,
    /// Growth over earth.
    Grass,
}

impl Look {
    /// `[rock, soil, grass]` weights, as the ground shader reads them, for a material worn
    /// `wear` (0..1). Packed earth is a negative soil weight, taken beyond -1 by its wear (-2:
    /// worn smoothest); the shader draws its share as `|weight|` up to 1.
    pub fn weights(self, wear: f32) -> [f32; 3] {
        match self {
            Look::Plain => [0.0; 3],
            Look::Rock => [1.0, 0.0, 0.0],
            Look::Gravel => [0.55, 0.45, 0.0],
            Look::Soil => [0.0, 1.0, 0.0],
            Look::Earth => [0.0, -1.0 - wear, 0.0],
            Look::Grass => [0.0, 0.2, 0.8],
        }
    }
}

/// How a world's matter grows back by itself (a persistent world may heal; a match may not).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
pub struct Heal {
    /// How long a brick stays as it was left after the last time it was dug or filled, seconds.
    pub after_secs: f32,
    /// How often a resting brick takes a step back towards the ground it was, seconds.
    pub every_secs: f32,
    /// How far each step goes: fill units (fifteenths of a voxel's height) per voxel.
    pub step: u8,
}

/// A shape stamped into the ground at load: a tower, a wall, a bridge, a hollow (`"cut": true`).
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub name: String,
    pub shape: Shape,
    /// Material index, or `None` for a cut (the shape is emptied).
    pub material: Option<u8>,
}

/// The top of the ground `stamps` build over `land` at `(x, z)`, before anything is dug: the
/// land's ground with the stamps filled over it and cut out of it in their order (as
/// [`crate::Base`] stamps them), the highest of what is left; below everything where the column
/// is cut through. What stands on the ground a level builds (a plant, a hazard) stands on this.
pub fn built_top(land: &integra_terrain::Land, stamps: &[Stamp], x: f32, z: f32) -> f32 {
    // The column's solid runs, bottom up.
    let mut runs: Vec<(f32, f32)> = vec![(f32::NEG_INFINITY, land.ground.height_at(x, z))];
    for stamp in stamps {
        let Some((lo, hi)) = stamp.shape.interval(x, z, 1.0) else { continue };
        let mut next: Vec<(f32, f32)> = Vec::with_capacity(runs.len() + 1);
        if stamp.material.is_some() {
            let (mut a, mut b) = (lo, hi);
            for &(r0, r1) in &runs {
                if r1 < a || r0 > b {
                    next.push((r0, r1));
                } else {
                    (a, b) = (a.min(r0), b.max(r1));
                }
            }
            next.push((a, b));
            next.sort_by(|p, q| p.0.total_cmp(&q.0));
        } else {
            for &(r0, r1) in &runs {
                if r1 <= lo || r0 >= hi {
                    next.push((r0, r1));
                    continue;
                }
                if r0 < lo {
                    next.push((r0, lo));
                }
                if r1 > hi {
                    next.push((hi, r1));
                }
            }
        }
        runs = next;
    }
    runs.last().map_or(f32::NEG_INFINITY, |r| r.1)
}

/// A level's matter, resolved: materials by index, the ground's by zone index.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Voxel edge, metres.
    pub voxel: f32,
    /// How far under the generated surface the ground can be dug before bedrock, metres.
    pub depth: f32,
    /// How deep the zone's own material goes before `deep`, metres.
    pub soil_depth: f32,
    /// Material index under the soil.
    pub deep: u8,
    /// The top material of each zone of the land (by zone index); `default` for zones not named.
    pub zones: Vec<u8>,
    pub default: u8,
    /// Index 0 is bedrock.
    pub materials: Vec<Material>,
    pub heal: Option<Heal>,
    pub stamps: Vec<Stamp>,
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    note: Option<String>,
    voxel: f32,
    depth: f32,
    #[serde(default = "soil_depth")]
    soil_depth: f32,
    deep: String,
    ground: GroundFile,
    materials: Vec<MaterialFile>,
    #[serde(default)]
    heal: Option<Heal>,
    #[serde(default)]
    stamps: Vec<StampFile>,
}

fn soil_depth() -> f32 {
    1.0
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct GroundFile {
    default: String,
    #[serde(default)]
    zones: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct MaterialFile {
    name: String,
    resistance: f32,
    color: [f32; 3],
    #[serde(default = "rough")]
    roughness: f32,
    #[serde(default)]
    look: Look,
    #[serde(default)]
    wear: f32,
    #[serde(default)]
    dust: f32,
    #[serde(default)]
    debris: f32,
    #[serde(default)]
    loose: bool,
    #[serde(default)]
    unseen: bool,
}

fn rough() -> f32 {
    0.9
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields)]
struct StampFile {
    name: String,
    #[serde(default)]
    note: Option<String>,
    shape: ShapeFile,
    #[serde(default)]
    material: Option<String>,
    #[serde(default)]
    cut: bool,
    /// Moved by this much (so a group of stamps can be written around its own origin).
    #[serde(default)]
    offset: [f32; 3],
}

#[derive(Deserialize)]
#[serde(crate = "integra_kernel::serde", deny_unknown_fields, rename_all = "lowercase")]
enum ShapeFile {
    Box { min: [f32; 3], max: [f32; 3] },
    Sphere { center: [f32; 3], radius: f32 },
    Cylinder { base: [f32; 3], radius: f32, height: f32 },
    Capsule { a: [f32; 3], b: [f32; 3], radius: f32 },
    Slab { a: [f32; 3], b: [f32; 3], radius: f32, bottom: f32 },
}

impl ShapeFile {
    fn shape(&self, offset: Vec3) -> Shape {
        let v = |a: &[f32; 3]| Vec3::from_array(*a) + offset;
        match self {
            ShapeFile::Box { min, max } => Shape::Box { min: v(min), max: v(max) },
            ShapeFile::Sphere { center, radius } => Shape::Sphere { center: v(center), radius: *radius },
            ShapeFile::Cylinder { base, radius, height } => {
                Shape::Cylinder { base: v(base), radius: *radius, height: *height }
            }
            ShapeFile::Capsule { a, b, radius } => Shape::Capsule { a: v(a), b: v(b), radius: *radius },
            ShapeFile::Slab { a, b, radius, bottom } => {
                Shape::Slab { a: v(a), b: v(b), radius: *radius, bottom: bottom + offset.y }
            }
        }
    }
}

impl Config {
    /// A config from JSON, its ground resolved against the land's zone names (in zone index
    /// order).
    pub fn parse(json: &serde_json::Value, zone_names: &[&str]) -> Result<Config, String> {
        let file: ConfigFile = serde_json::from_value(json.clone()).map_err(|e| e.to_string())?;
        let _ = file.note;
        if !(file.voxel >= 0.05 && file.voxel <= 2.0) {
            return Err(format!("voxel must be 0.05..2 metres, is {}", file.voxel));
        }
        if !(file.depth >= 0.0 && file.depth <= 64.0) {
            return Err(format!("depth must be 0..64 metres, is {}", file.depth));
        }
        if file.materials.is_empty() || file.materials.len() >= MATERIALS {
            return Err(format!("1 to {} materials, not {}", MATERIALS - 1, file.materials.len()));
        }
        let mut materials = vec![Material {
            name: "bedrock".into(),
            resistance: f32::INFINITY,
            color: [0.2, 0.19, 0.18],
            roughness: 0.95,
            look: Look::Rock,
            wear: 0.0,
            dust: 0.0,
            debris: 0.0,
            loose: false,
            unseen: false,
        }];
        for m in &file.materials {
            if m.name == "bedrock" || materials.iter().any(|k| k.name == m.name) {
                return Err(format!("material `{}` is named twice (bedrock is built in)", m.name));
            }
            if !(m.resistance >= 0.0) || !(0.0..=1.0).contains(&m.dust) || !(0.0..=1.0).contains(&m.debris) {
                return Err(format!("material `{}`: resistance >= 0, dust and debris 0..1", m.name));
            }
            if !(0.0..=1.0).contains(&m.wear) || (m.wear > 0.0 && m.look != Look::Earth) {
                return Err(format!("material `{}`: wear is 0..1, and only packed earth (look `earth`) is worn", m.name));
            }
            materials.push(Material {
                name: m.name.clone(),
                resistance: m.resistance,
                color: m.color,
                roughness: m.roughness,
                look: m.look,
                wear: m.wear,
                dust: m.dust,
                debris: m.debris,
                loose: m.loose,
                unseen: m.unseen,
            });
        }
        let index = |name: &str, what: &str| -> Result<u8, String> {
            materials.iter().position(|m| m.name == name).map(|i| i as u8).ok_or_else(|| {
                let known: Vec<&str> = materials.iter().map(|m| m.name.as_str()).collect();
                format!("{what}: no material `{name}` (one of {})", known.join(", "))
            })
        };
        let default = index(&file.ground.default, "ground.default")?;
        // Zones the land does not have are left out: one config serves several terrains.
        for material in file.ground.zones.values() {
            index(material, "ground.zones")?;
        }
        let zones = zone_names
            .iter()
            .map(|z| file.ground.zones.get(*z).map_or(Ok(default), |m| index(m, &format!("ground.zones.{z}"))))
            .collect::<Result<Vec<u8>, String>>()?;
        let deep = index(&file.deep, "deep")?;
        if let Some(h) = &file.heal
            && !(h.after_secs >= 0.0 && h.every_secs > 0.0 && h.step > 0 && h.step <= crate::FULL)
        {
            return Err("heal: after_secs >= 0, every_secs > 0, step 1..15".into());
        }
        let mut stamps = Vec::new();
        for s in &file.stamps {
            let _ = &s.note;
            let material = match (&s.material, s.cut) {
                (Some(m), false) => Some(index(m, &format!("stamp `{}`", s.name))?),
                (None, true) => None,
                _ => return Err(format!("stamp `{}`: give a material, or \"cut\": true", s.name)),
            };
            let shape = s.shape(Vec3::from_array(s.offset));
            shape.check().map_err(|e| format!("stamp `{}`: {e}", s.name))?;
            stamps.push(Stamp { name: s.name.clone(), shape, material });
        }
        let _ = BEDROCK;
        Ok(Config {
            voxel: file.voxel,
            depth: file.depth,
            soil_depth: file.soil_depth,
            deep,
            zones,
            default,
            materials,
            heal: file.heal,
            stamps,
        })
    }

    /// The material called `name`.
    pub fn material(&self, name: &str) -> Option<u8> {
        self.materials.iter().position(|m| m.name == name).map(|i| i as u8)
    }

    /// A hash of everything that decides what the matter is (for a world to refuse matter made
    /// under another config).
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv64::default();
        for v in [self.voxel, self.depth, self.soil_depth] {
            h.write_f32(v);
        }
        h.write(&[self.deep, self.default]);
        h.write(&self.zones);
        for m in &self.materials {
            h.write(m.name.as_bytes());
            h.write_f32(m.resistance);
            h.write(&[m.loose as u8]);
        }
        for s in &self.stamps {
            h.write(&[s.material.map_or(255, |m| m)]);
            s.shape.hash_into(&mut h);
        }
        h.finish()
    }
}

impl StampFile {
    fn shape(&self, offset: Vec3) -> Shape {
        self.shape.shape(offset)
    }
}
