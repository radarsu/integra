//! Plants standing in a kit: a tree in a yard, a pine in its pot. Each is a plant recipe of its own
//! ([`integra_props::Plant`]) built as the wild's are, a trunk, branches and cards of leaves the
//! wind moves, and drawn with their shadings: a crown is never a mass of the kit's own faces.

use integra_props::{Detail, Part, Pattern, Plant, Recipe, Shading};
use serde::Deserialize;

use crate::Placement;

/// How finely a kit's plants are built at its near, mid and far levels.
const DETAIL: [Detail; 3] = [Detail::Full, Detail::Far, Detail::Distant];

/// One plant of a kit.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planted {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub plant: Plant,
    /// Which of the plants the recipe grows it is: every copy of the kit has the same.
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub at: [f32; 3],
    /// Degrees about up, +z towards +x.
    #[serde(default)]
    pub yaw: f32,
    #[serde(default = "crate::kit::one")]
    pub scale: f32,
}

impl Planted {
    fn recipe(&self) -> Recipe {
        Recipe { name: self.name.clone(), note: None, plant: Some(self.plant.clone()), rock: None }
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        self.recipe().validate()?;
        if self.scale <= 0.0 {
            return Err(format!("`{}`: scale: above 0", self.name));
        }
        Ok(())
    }
}

/// `plants` in their kit's frame at its three levels, each level one part per shading, their cards
/// marked as a tended plant's ([`Pattern::TENDED`]; blades are cleared as narrowly already).
pub(crate) fn grown(plants: &[Planted]) -> [Vec<Part>; 3] {
    DETAIL.map(|detail| {
        let mut out = Vec::new();
        for p in plants {
            let place = Placement { at: p.at, yaw: p.yaw.to_radians(), scale: p.scale };
            stand(&mut out, &integra_props::build(&p.recipe(), p.seed, detail).parts, &place);
        }
        let cards = out.iter_mut().filter(|p| p.shading == Shading::Foliage).flat_map(|p| &mut p.vertices);
        cards.filter(|v| v.params[2] < Pattern::Blade.code()).for_each(|v| v.params[2] += Pattern::TENDED);
        out
    })
}

/// `parts` stood at `place`, merged into `out`'s part of the same shading.
fn stand(out: &mut Vec<Part>, parts: &[Part], place: &Placement) {
    for part in parts {
        let at = out.iter().position(|p| p.shading == part.shading).unwrap_or_else(|| {
            out.push(Part::new(part.shading));
            out.len() - 1
        });
        let into = &mut out[at];
        let first = into.vertices.len() as u32;
        into.vertices.extend(part.vertices.iter().map(|v| integra_props::Vertex {
            position: place.point(v.position),
            normal: place.dir(v.normal),
            sway: v.sway * place.scale,
            ..*v
        }));
        into.indices.extend(part.indices.iter().map(|i| i + first));
    }
}
