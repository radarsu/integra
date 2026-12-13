//! What a town's buildings and furnishings look like: a [`Style`], given to the planner with
//! the recipe. The planner decides where everything stands (roads, lots, foundations, the
//! furnishings' places are the style's to choose among the recipe's `furnish` rules, those
//! placed by hand where their `spots` say); the style builds what stands there, piece by
//! piece, with a [`Builder`]. A recipe names its forms (`archetypes[].form`), interiors
//! (`archetypes[].interior`), furnishings (`furnish[].item`) and fittings (`fittings`) in the
//! style's own words, and [`Style::check`] says whether it knows them all.
//!
//! A style builds in two phases. [`Style::build`] (and [`Style::furnish`]) make the rules
//! building, deterministically, wherever the town is planned (the server too), and leave
//! [`crate::Hook`]s for its looks; [`Style::dress`] makes its presentation from them, only where
//! it is drawn ([`crate::dress`]).
//!
//! [`Blocks`] is the style this crate ships: every archetype a plain block of its size and
//! floors, nothing furnished. What tools preview a town's plan with, whatever style it was
//! written for.

use integra_kernel::Random;

use crate::dress::Dresser;
use crate::forms::{self, Builder, DOOR_HEIGHT, DOOR_WIDTH, Flight, GardenPlot, Plot, SLAB, STAIR_CLEAR, STAIR_LANDING, WALL};
use crate::planner::Planner;
use crate::recipe::{Archetype, Recipe};
use crate::Role;

/// Builds a town's buildings and furnishings. Deterministic like planning (basic float
/// operations and `sqrt` only, drawing only from the `rng` it is given).
pub trait Style {
    /// Whether `recipe` names only forms, interiors, items and fittings this style builds.
    fn check(&self, recipe: &Recipe) -> Result<(), String>;

    /// What the planner needs to know about an archetype's form (`None`: the style's default).
    fn form(&self, form: Option<&str>) -> FormTraits;

    /// Build the archetype of `plot` with `b` (the building is begun; the planner finishes it):
    /// its foundation ([`forms::foundation`]), its storeys and roof, its rooms' furniture, and
    /// the hooks its presentation is dressed from ([`Builder::dress`]). Returns how many floors
    /// it has.
    fn build(&self, b: &mut Builder, plot: &Plot, rng: &mut Random) -> u32;

    /// Dress `d`'s building: its decor, from the rules town (its pieces, windows, doors,
    /// stairs, its plot) and the hooks it was left with. Presentation, never planning: any float
    /// math, randomness only from [`Dresser::random`]. By default its hooks, in order
    /// ([`Dresser::hooks`]).
    fn dress(&self, d: &mut Dresser) {
        d.hooks();
    }

    /// Build the garden of `plot` with `b` (the building is begun; the planner finishes it):
    /// what it stands on and what closes it, and the hooks its presentation is dressed from. By
    /// default as [`forms::garden`] builds it.
    fn garden(&self, b: &mut Builder, plot: &GardenPlot) {
        forms::garden(b, plot);
    }

    /// Place the recipe's furnishings (`recipe.furnish`), once every building stands: each a
    /// building of its own ([`crate::What::Item`]).
    fn furnish(&self, p: &mut Planner);

    /// Whether animals graze where furnishing `item` is laid (fields): a pasture at each of its
    /// resource sites.
    fn grazed(&self, item: &str) -> bool;

    /// Where the supports of an archetype whose form spans a road ([`FormTraits::spans_road`])
    /// stand on a footprint `width` across its front and `depth` deep: rectangles
    /// `[x0, z0, x1, z1]` in its frame (x across its front, z forward), the only ground it holds.
    fn supports(&self, archetype: &Archetype, width: f32, depth: f32) -> Vec<[f32; 4]>;

    /// How far furnishing `item` reaches from where it stands, metres: the ground one placed by
    /// hand ([`crate::recipe::Furnish::spots`]) holds from the start, so the roads and lots the
    /// town grows keep off it.
    fn reach(&self, item: &str) -> f32;
}

/// What the planner treats a form as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormTraits {
    /// It has a doorway at its front: the way out of it is kept clear.
    pub entrance: bool,
    /// It stands over a road (a gate): set at the ground's mean height, no yard, nothing of
    /// the ground claimed but where its supports stand.
    pub spans_road: bool,
}

/// Every archetype a plain block: a plinth or a deck on posts, a storey per floor with a doorway
/// in its front, a stair up to each storey above and a flat roof, in the archetype's wall,
/// floor, roof, frame and base materials. Any form, interior or fitting; no furnishings.
pub struct Blocks;

impl Style for Blocks {
    fn check(&self, _: &Recipe) -> Result<(), String> {
        Ok(())
    }

    fn form(&self, _: Option<&str>) -> FormTraits {
        FormTraits { entrance: true, spans_road: false }
    }

    fn build(&self, b: &mut Builder, plot: &Plot, rng: &mut Random) -> u32 {
        let recipe = b.p.recipe;
        let a = &recipe.archetypes[plot.archetype];
        let material = |c: &crate::recipe::Choice, rng: &mut Random| {
            let k = rng.below(c.names().len() as u32);
            recipe.material(c.pick(k)).expect("validated") as u16
        };
        let [wall, frame, roof, floor, base] =
            [&a.materials.wall, &a.materials.frame, &a.materials.roof, &a.materials.floor, &a.materials.base].map(|c| material(c, rng));
        // Tall enough for a doorway under its lintel ([`crate::Door`]'s contract).
        let (h, span) = (a.floor_height.max(crate::DOORWAY_HEIGHT + 0.6), a.floors[1] - a.floors[0]);
        let floors = a.floors[0] + rng.below(span + 1) + plot.raise;
        let (hw, hd) = (plot.width * 0.5, plot.depth * 0.5);
        let mut below = forms::foundation(b, plot, base, frame, floor);
        let mut room_below: Option<(u32, Flight)> = None;
        let mut built = 0;
        for k in 0..floors {
            let y0 = k as f32 * h;
            // The floor over the storey below, its stairwell left open.
            if let Some((_, f)) = &room_below {
                let well = f.well(SLAB);
                let mut slabs = Vec::new();
                for [x0, z0, x1, z1] in forms::around([-hw + WALL, -hd + WALL, hw - WALL, hd - WALL], Some(well)) {
                    slabs.push(b.piece([x0, y0 - SLAB, z0], [x1, y0, z1], floor, Role::Floor, &below));
                }
                below = slabs;
            }
            let storey = b.storey([-hw + WALL, y0, -hd + WALL], [hw - WALL, y0 + h - SLAB, hd - WALL]);
            if let Some((from, f)) = room_below.take() {
                forms::flight(b, &f, floor, &below, from, storey);
            }
            let walls = if k == 0 {
                // A doorway in the middle of the front.
                let half = (plot.width * 0.25).clamp(crate::DOORWAY_WIDTH * 0.5, DOOR_WIDTH * 0.5);
                let top = (h - 0.6).min(DOOR_HEIGHT);
                let left = b.piece([-hw, y0, hd - WALL], [-half, y0 + h, hd], wall, Role::Wall, &below);
                let right = b.piece([half, y0, hd - WALL], [hw, y0 + h, hd], wall, Role::Wall, &below);
                let lintel = b.piece([-half, y0 + top, hd - WALL], [half, y0 + h, hd], wall, Role::Beam, &[left, right]);
                b.door(storey, [-half, y0, hd - WALL], [half, y0 + top, hd], [0.0, 0.0, 1.0]);
                vec![left, right, lintel]
            } else {
                vec![b.piece([-hw, y0, hd - WALL], [hw, y0 + h, hd], wall, Role::Wall, &below)]
            };
            let back = b.piece([-hw, y0, -hd], [hw, y0 + h, -hd + WALL], wall, Role::Wall, &below);
            let sides = [
                b.piece([-hw, y0, -hd + WALL], [-hw + WALL, y0 + h, hd - WALL], wall, Role::Wall, &below),
                b.piece([hw - WALL, y0, -hd + WALL], [hw, y0 + h, hd - WALL], wall, Role::Wall, &below),
            ];
            below = walls.into_iter().chain([back]).chain(sides).collect();
            built = k + 1;
            if k + 1 < floors {
                // A stair along the left wall to the storey above, rising towards the front.
                let x = [-hw + WALL, -hw + WALL + forms::STAIR_WIDTH];
                match Flight::fit(x, -hd + WALL + STAIR_LANDING, hd - WALL - STAIR_CLEAR, y0, h) {
                    Some(f) => room_below = Some((storey, f)),
                    None => break,
                }
            }
        }
        let top = built as f32 * h;
        b.piece([-hw, top - SLAB, -hd], [hw, top, hd], roof, Role::Roof, &below);
        built
    }

    fn furnish(&self, _: &mut Planner) {}

    fn grazed(&self, _: &str) -> bool {
        false
    }

    fn supports(&self, _: &Archetype, _: f32, _: f32) -> Vec<[f32; 4]> {
        Vec::new()
    }

    fn reach(&self, _: &str) -> f32 {
        0.0
    }
}
