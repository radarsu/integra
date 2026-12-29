//! What a thing is covered in: lines working out its colour, roughness and metalness from photographs,
//! noise and where on the thing a texel is, and the relief laid on its form.

use serde::Deserialize;

use crate::expr::{Lines, Place, Program, Value};
use crate::maps::{Library, Placed};
use crate::skin::CARRIED;

/// What a surface's lines may ask of a texel, before what its points carry: metres along the surface
/// (`v` up it), its place, how far it faces up, how much light from all round reaches it (1 all),
/// how much of an edge or of a hollow it is.
pub const TEXEL: [&str; 9] = ["u", "v", "x", "y", "z", "up", "occlusion", "edge", "hollow"];
pub const OCCLUSION: usize = 6;
pub const EDGE: usize = 7;
pub const HOLLOW: usize = 8;

/// A surface as a recipe writes it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// `name = expression`, each over those before it.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Linear light.
    pub color: String,
    pub roughness: String,
    #[serde(default)]
    pub metalness: Option<String>,
    #[serde(default)]
    pub relief: Vec<Relief>,
    /// Metres it stands out of its form.
    #[serde(default)]
    pub height: Option<String>,
    /// Shaded round however sharply its faces meet: cord, straw, a rod of six sides.
    #[serde(default)]
    pub round: bool,
}

/// A photographed normal map laid on a surface.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Relief {
    pub map: String,
    /// How many times a metre holds it: one number, or one each way.
    pub scale: Scale,
    #[serde(default)]
    pub turn: f32,
    #[serde(default = "whole")]
    pub strength: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Scale {
    Both(f32),
    Each([f32; 2]),
}

impl Scale {
    fn each(self) -> [f32; 2] {
        match self {
            Scale::Both(v) => [v; 2],
            Scale::Each(v) => v,
        }
    }
}

fn whole() -> String {
    "1".into()
}

/// A surface ready to be worked out.
pub struct Surface {
    program: Program,
    color: usize,
    roughness: usize,
    metalness: usize,
    relief: Vec<(Placed, usize)>,
    height: Option<usize>,
    pub round: bool,
}

/// What a surface is at a texel.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub color: Value,
    pub roughness: f32,
    pub metalness: f32,
    /// How steeply it leans along the surface and up it.
    pub slope: [f32; 2],
}

impl Surface {
    /// `carried`: what the thing's points carry, by name.
    pub fn new(recipe: &Recipe, library: &mut Library, carried: &[&str]) -> Result<Surface, String> {
        let given: Vec<&str> = TEXEL.iter().chain(carried).copied().collect();
        let mut lines = Lines::new(library, &given);
        recipe.lines.iter().try_for_each(|l| lines.line(l))?;
        let color = lines.expression(&recipe.color)?;
        let roughness = lines.expression(&recipe.roughness)?;
        let metalness = lines.expression(recipe.metalness.as_deref().unwrap_or("0"))?;
        let relief = recipe
            .relief
            .iter()
            .map(|r| Ok((lines.laid(&r.map, r.scale.each(), r.turn)?, lines.expression(&r.strength)?)))
            .collect::<Result<_, String>>()?;
        let height = recipe.height.as_ref().map(|h| lines.expression(h)).transpose()?;
        Ok(Surface { program: lines.done(), color, roughness, metalness, relief, height, round: recipe.round })
    }

    /// Whether it asks for the `i`th of [`TEXEL`], [`CARRIED`] and the rest.
    pub fn asks(&self, i: usize) -> bool {
        self.program.asks(i)
    }

    /// What it is where `given` says; `scratch` is reused from texel to texel.
    pub fn look(&self, given: &mut [Value], place: Place, scratch: &mut Vec<Value>) -> Look {
        self.program.run(given, Some(place), scratch);
        let (color, roughness, metalness) = (scratch[self.color], scratch[self.roughness][0], scratch[self.metalness][0]);
        let mut slope = [0.0f32; 2];
        for (map, strength) in &self.relief {
            let n = place.library.look(map, place.at, place.texel).map(|v| v * 2.0 - 1.0);
            let steep = scratch[*strength][0] / n[2].max(0.1);
            let along = map.along([n[0] * steep, n[1] * steep]);
            slope = [slope[0] + along[0], slope[1] + along[1]];
        }
        if let Some(height) = self.height {
            let here = scratch[height][0];
            let step = place.texel.max(1e-6);
            for (k, slope) in slope.iter_mut().enumerate() {
                let (was, mut at) = ([given[k], given[2], given[3], given[4]], place.at);
                at[k] += step;
                given[k] = [at[k]; 3];
                for (axis, way) in place.ways[k].iter().enumerate() {
                    given[2 + axis] = given[2 + axis].map(|v| v + way * step);
                }
                self.program.run(given, Some(Place { at, ..place }), scratch);
                [given[k], given[2], given[3], given[4]] = was;
                // What rises along the surface leans back.
                *slope -= (scratch[height][0] - here) / step;
            }
        }
        Look { color, roughness, metalness, slope }
    }
}

/// The names every thing's points carry.
pub fn carried(more: &[(String, Vec<f32>)]) -> Vec<&str> {
    if more.is_empty() { CARRIED.to_vec() } else { more.iter().map(|(n, _)| n.as_str()).collect() }
}
