//! Details: the small things on the ground between the scatter's trees, bushes and boulders
//! (ferns, flowers, mushrooms, fallen branches, litter, pebbles, shells, seedlings), a recipe's
//! `details` layers generated square by square for drawing. Like [`crate::cover`] this is
//! presentation, never part of the simulation or the fingerprint, and deterministic all the same:
//! every [`CELL`] of every layer draws from its own seeded stream, so a square holds the same
//! pieces however the map is cut into squares and whenever it is generated again.
//!
//! Where a piece grows is ecology, not a sprinkle (see [`crate::ecology`]):
//!
//! - **density by zone**, blended across zone borders, as the densest it gets where every
//!   condition holds;
//! - **the site**: the layer's [`Ecology`] bands over moisture, slope, sun (from the ground's
//!   normal and the hero sun), the distance to water, to the nearest tree and the crowns' shade;
//! - **clumps**: noise patches of `scale` metres, and seed points (`seeds` per m², each a clump of
//!   `radius`), so a species grows in colonies with open ground between;
//! - **competition**: layers naming the same `compete` group share the ground. Each has a vigour
//!   field of its own; at a point only the species best suited there (its site times its vigour)
//!   grows, others only near a tie, so species hold patches and meet along borders;
//! - **taper**: scale shrinks with the distance from the nearest trunk across a `taper` band, so
//!   saplings and shrubs at a wood's border grade it down to the open;
//! - **pigment**: each piece's colour drawn towards the hue of the ground beneath it.
//!
//! Each piece carries its `rank` (0..1) within the density it was kept at: a drawer thinning with
//! distance or for a weaker machine keeps those under a threshold, always a subset of the full set.

use std::cell::OnceCell;

use integra_math::ease::smoothstep;
use integra_math::random::Rng;
use integra_math::vec::{self, cross, dot, normalize_or, perpendicular};

use crate::ecology::{Field, Site, Spot, ZoneDensity, cell_stream, cells, chance_count};
use crate::grid::Grid;
use crate::mesh::Appearance;
use crate::noise::Fractal;
use crate::num::{clamp01, derive, hash2, lerp, salt};
use crate::recipe::{Clumps, DetailLayer, Ecology, Pose};
use crate::{Land, Props};

/// Side of the cells each with its own random stream, metres. Squares asked for are made of them
/// (their corners and sides are whole multiples of it).
pub const CELL: i32 = 4;
/// Side of the cells clump seeds are drawn in, metres (a clump's radius is at most this).
pub const SEED_CELL: f32 = 16.0;
/// How close to the best competitor's score a species still grows, as a share of it.
const TIE: f32 = 0.08;
/// What a bound is raised by to stay one whatever the rounding of what it bounds: a product of a few shares, none of
/// them over 1 but by a last bit or two.
const ROUNDING: f32 = 1.001;

/// One piece, ready to draw. Plain data, carried bit for bit by any serde format (generated off a
/// page's thread and handed over).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Piece {
    /// Its layer (an index into the recipe's `details`) and which of the layer's variants.
    pub layer: u16,
    pub variant: u16,
    /// Mesh space (base at the origin, Y up) → world, column-major: posed on the ground, turned,
    /// scaled and moved to its root.
    pub transform: [[f32; 4]; 4],
    /// Its root, world metres.
    pub position: [f32; 3],
    pub scale: f32,
    /// Linear RGB multiplier: its own brightness and the ground's hue.
    pub color: [f32; 3],
    /// Where it ranks within the density it was kept at, 0..1.
    pub rank: f32,
}

/// A layer ready to generate from.
struct Layer {
    spec: DetailLayer,
    /// What it asks of a site but the sun, which is dear to tell.
    but_sun: Ecology,
    /// Pieces per m².
    density: ZoneDensity,
    seed: u64,
    patches: Option<Fractal>,
    vigour: Fractal,
    group: Option<usize>,
}

/// A map's detail layers with what they need from the ground, from which squares of pieces are
/// generated on demand.
pub struct Details {
    field: Field,
    colors: Grid<[f32; 3]>,
    sun: [f32; 3],
    layers: Vec<Layer>,
    /// Per competition group, its layers.
    groups: Vec<Vec<usize>>,
}

/// The mesh-to-world axes of a piece turned by `yaw` and posed on ground with normal `n`
/// (`tilt`: 0..1, how far from its pose's own lean it sways).
fn axes(pose: Pose, yaw: f32, n: [f32; 3], tilt: f32) -> [[f32; 3]; 3] {
    let (sin, cos) = yaw.sin_cos();
    let e = [cos, 0.0, -sin];
    match pose {
        Pose::Upright => {
            // A slight lean, any way.
            let lean = (tilt - 0.5) * 0.12;
            let y = normalize_or([e[0] * lean, 1.0, e[2] * lean], vec::UP);
            let x = normalize_or(cross(y, [sin, 0.0, cos]), perpendicular(y));
            [x, y, cross(x, y)]
        }
        Pose::Ground => {
            let y = n;
            let x = normalize_or(vec::sub(e, vec::scale(n, dot(n, e))), perpendicular(n));
            [x, y, cross(x, y)]
        }
        Pose::Lying => {
            // Its length along the ground, its up (+Z) out of the ground, propped a little.
            let along = normalize_or(vec::sub(e, vec::scale(n, dot(n, e))), perpendicular(n));
            let prop = 0.06 + 0.08 * tilt;
            let y = normalize_or(vec::add(along, vec::scale(n, prop)), along);
            let z = n;
            [cross(y, z), y, z]
        }
    }
}

impl Details {
    /// The details of `land` over ground that looks like `look` (from [`crate::mesh::appearance`]),
    /// with the trees of `props`, lit by a hero sun towards `sun` (any length).
    pub fn new(land: &Land, props: Option<&Props>, look: &Appearance, sun: [f32; 3]) -> Details {
        let zones = &land.recipe.zones.rules;
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        let layers = land
            .recipe
            .details
            .iter()
            .enumerate()
            .map(|(index, spec)| {
                // Nothing loose on a bank: only what roots there.
                let loose = spec.pose != Pose::Upright;
                let density = zones
                    .iter()
                    .map(|z| if z.bank && loose { 0.0 } else { spec.density.get(&z.name).copied().unwrap_or(0.0) })
                    .collect();
                let seed = derive(land.seed, salt(&format!("details {}", spec.name)));
                let patches =
                    spec.clumps.as_ref().and_then(|c| c.scale).map(|_| Fractal::fbm(derive(seed, 1) as u32, 3));
                let vigour = Fractal::fbm(derive(seed, 2) as u32, 2);
                let group = spec.compete.as_ref().map(|c| {
                    let at = groups.iter().position(|(name, _)| *name == c.group).unwrap_or_else(|| {
                        groups.push((c.group.clone(), Vec::new()));
                        groups.len() - 1
                    });
                    groups[at].1.push(index);
                    at
                });
                let but_sun = Ecology { sun: None, ..spec.ecology.clone() };
                let density = ZoneDensity::new(density);
                Layer { spec: spec.clone(), but_sun, density, seed, patches, vigour, group }
            })
            .collect();
        let sun = normalize_or(sun, vec::UP);
        let sun = if sun[1] < 0.05 { normalize_or([sun[0], 0.05, sun[2]], vec::UP) } else { sun };
        Details {
            field: Field::new(land, props),
            colors: look.colors.clone(),
            sun,
            layers,
            groups: groups.into_iter().map(|(_, l)| l).collect(),
        }
    }

    /// Whether `land` grows any details at all, without working out how its ground looks.
    pub fn grows(land: &Land) -> bool {
        let zones = &land.recipe.zones.rules;
        land.recipe.details.iter().any(|spec| zones.iter().any(|z| spec.density.get(&z.name).is_some_and(|&d| d > 0.0)))
    }

    /// The pieces of every layer rooted in the square of side `size` metres from `corner`
    /// (metres; both whole multiples of [`CELL`]), each layer's density scaled by `density`
    /// (0..1: a thinner set is a subset of the full one). `wanted` picks the layers to generate.
    pub fn pieces(
        &self,
        land: &Land,
        corner: [i32; 2],
        size: u32,
        density: f32,
        wanted: impl Fn(usize) -> bool,
    ) -> Vec<Piece> {
        let mut out = Vec::new();
        let density = clamp01(density);
        let grows = |index: usize, layer: &Layer| layer.density.most > 0.0 && wanted(index);
        if density <= 0.0 || !self.layers.iter().enumerate().any(|(index, layer)| grows(index, layer)) {
            return out;
        }
        let first = [corner[0].div_euclid(CELL), corner[1].div_euclid(CELL)];
        let n = (size as i32 + CELL - 1) / CELL;
        let cells = cells(land, first, n, CELL as f32);
        let seeds: Vec<OnceCell<Seeds>> = self.layers.iter().map(|_| OnceCell::new()).collect();
        let square = Square { land, first: first.map(|c| c * CELL), size: n * CELL, seeds: &seeds };
        for (index, layer) in self.layers.iter().enumerate() {
            if !grows(index, layer) {
                continue;
            }
            // A cell where the layer cannot grow is not looked at: each draws numbers of its own.
            for &(cell, _) in cells.iter().filter(|(_, over)| layer.density.may_grow(*over)) {
                self.cell(&square, index, cell, density, &mut out);
            }
        }
        out
    }

    /// One cell of one layer.
    fn cell(&self, square: &Square, index: usize, [cx, cz]: [i32; 2], density: f32, out: &mut Vec<Piece>) {
        let land = square.land;
        let layer = &self.layers[index];
        let spec = &layer.spec;
        let c = CELL as f32;
        let (mut rng, count) = cell_stream(layer.seed, [cx, cz], layer.density.most * c * c);
        let frame = land.frame();
        let variants = spec.variants.max(1);
        for _ in 0..count {
            // Every candidate draws the same numbers whether kept or not, so neighbours stay put.
            let x = (cx as f32 + rng.unit()) * c;
            let z = (cz as f32 + rng.unit()) * c;
            let keep = rng.unit();
            let yaw = rng.unit() * std::f32::consts::TAU;
            let size = rng.unit();
            let variant = ((rng.unit() * variants as f32) as u32).min(variants - 1);
            let tilt = rng.unit();
            let shade = rng.unit();
            if !frame.contains(x, z) {
                continue;
            }
            // What tells most candidates away for the least work first: no suit and no clumping makes more of a place
            // than its zone does.
            let spot = Spot::new(&frame, x, z);
            let by_zone = layer.density.at(land, spec.ramp, &spot);
            let zone_share = by_zone / layer.density.most;
            if by_zone <= 0.0 || keep >= clamp01(zone_share * ROUNDING) * density {
                continue;
            }
            let mut site = self.field.shaded(land, x, z, &spot);
            let ground = site.height;
            if spec.ecology.shore.is_none() && spot.water(land).is_some_and(|level| level > ground - 0.05) {
                continue;
            }
            let mut suit = layer.but_sun.suit(&site);
            if suit <= 0.0 || keep >= clamp01(zone_share * suit * ROUNDING) * density {
                continue;
            }
            self.field.lit(land, self.sun, x, z, &mut site);
            if spec.ecology.sun.is_some() {
                suit = spec.ecology.suit(&site);
                if suit <= 0.0 {
                    continue;
                }
            }
            let here = clamp01(zone_share * suit * self.clumps(square, index, x, z));
            if here <= 0.0 || keep >= here * density {
                continue;
            }
            if !self.wins(square, index, &site, &spot, here, x, z) {
                continue;
            }
            let scale = match spec.taper {
                Some([near, far]) => {
                    let t = clamp01((site.trees - near) / (far - near).max(1e-3));
                    lerp(spec.scale[1], spec.scale[0], t) * (0.88 + 0.24 * size)
                }
                None => lerp(spec.scale[0], spec.scale[1], size),
            };
            let [ax, ay, az] = axes(spec.pose, yaw, site.normal, tilt);
            let position = [x, ground - spec.sink * scale, z];
            let transform = [
                [ax[0] * scale, ax[1] * scale, ax[2] * scale, 0.0],
                [ay[0] * scale, ay[1] * scale, ay[2] * scale, 0.0],
                [az[0] * scale, az[1] * scale, az[2] * scale, 0.0],
                [position[0], position[1], position[2], 1.0],
            ];
            let bright = 1.0 + (shade - 0.5) * 2.0 * spec.variation;
            let g = spot.blend(spot.corners(&self.colors.data));
            let mean = ((g[0] + g[1] + g[2]) / 3.0).max(1e-4);
            let color = [0, 1, 2].map(|k| lerp(1.0, (g[k] / mean).clamp(0.3, 2.0), spec.pigment) * bright);
            out.push(Piece {
                layer: index as u16,
                variant: variant as u16,
                transform,
                position,
                scale,
                color,
                rank: keep / (here * density),
            });
        }
    }

    /// A layer's clumping at a point: 1 without clumps; else between `1 - amount` (open ground)
    /// and 1 (in a clump).
    fn clumps(&self, square: &Square, index: usize, x: f32, z: f32) -> f32 {
        let layer = &self.layers[index];
        let Some(c) = &layer.spec.clumps else { return 1.0 };
        let mut inside = 0.0f32;
        if let (Some(noise), Some(scale)) = (&layer.patches, c.scale) {
            inside = smoothstep(-0.05, 0.35, noise.sample(x / scale, z / scale));
        }
        if c.seeds > 0.0 {
            let seeds = square.seeds[index].get_or_init(|| Seeds::new(layer.seed, c, square.first, square.size));
            for &[sx, sz, r] in seeds.near(x, z) {
                let apart = (x - sx) * (x - sx) + (z - sz) * (z - sz);
                // A clump is nothing from its edge on.
                if apart < r * r {
                    inside = inside.max(1.0 - smoothstep(r * 0.45, r, apart.sqrt()));
                }
            }
        }
        1.0 - c.amount + c.amount * inside
    }

    /// Whether a layer wins the ground at a point against the others of its competition group.
    #[allow(clippy::too_many_arguments)]
    fn wins(&self, square: &Square, index: usize, site: &Site, spot: &Spot, here: f32, x: f32, z: f32) -> bool {
        let layer = &self.layers[index];
        let (Some(group), Some(compete)) = (layer.group, &layer.spec.compete) else { return true };
        let score = |l: &Layer, share: f32| {
            let scale = l.spec.compete.as_ref().map_or(compete.scale, |c| c.scale);
            share * (0.05 + clamp01(0.5 + 1.2 * l.vigour.sample(x / scale + 17.3, z / scale - 4.1)))
        };
        let mine = OnceCell::new();
        self.groups[group].iter().filter(|&&o| o != index).all(|&o| {
            let other = &self.layers[o];
            let by_zone = other.density.at(square.land, other.spec.ramp, spot);
            if by_zone <= 0.0 {
                return true;
            }
            let share = by_zone / other.density.most * other.spec.ecology.suit(site);
            let mine = *mine.get_or_init(|| score(layer, here));
            // At its best, in a clump and at the height of its vigour, a share scores 1.05 times itself.
            mine >= share * (1.05 * ROUNDING) * (1.0 - TIE)
                || mine >= score(other, clamp01(share * self.clumps(square, o, x, z))) * (1.0 - TIE)
        })
    }
}

/// The square of the map pieces are asked for (its first corner and its side, whole metres), and what is found once
/// for all of it: the seeds of each layer's clumps, where they are asked after.
struct Square<'a> {
    land: &'a Land,
    first: [i32; 2],
    size: i32,
    seeds: &'a [OnceCell<Seeds>],
}

/// The seeds of a layer's clumps over a square and a [`SEED_CELL`] round it, cell by cell.
struct Seeds {
    /// The first cell and how many there are across.
    first: [i32; 2],
    across: usize,
    /// Where each cell's begin (and the last's end).
    starts: Vec<usize>,
    /// Each a place and the radius of its clump.
    seeds: Vec<[f32; 3]>,
}

impl Seeds {
    fn new(layer: u64, clumps: &Clumps, corner: [i32; 2], size: i32) -> Seeds {
        let of = |v: i32| (v as f32 / SEED_CELL).floor() as i32;
        let first = corner.map(|c| of(c) - 1);
        let last = corner.map(|c| of(c + size) + 1);
        let seed = derive(layer, 3);
        let expected = clumps.seeds * SEED_CELL * SEED_CELL;
        let (mut starts, mut seeds) = (vec![0], Vec::new());
        for b in first[1]..=last[1] {
            for a in first[0]..=last[0] {
                let mut rng = Rng { state: derive(seed, hash2(seed as u32, a, b) as u64) };
                let n = chance_count(&mut rng, expected);
                for _ in 0..n {
                    let sx = (a as f32 + rng.unit()) * SEED_CELL;
                    let sz = (b as f32 + rng.unit()) * SEED_CELL;
                    seeds.push([sx, sz, lerp(clumps.radius[0], clumps.radius[1], rng.unit())]);
                }
                starts.push(seeds.len());
            }
        }
        Seeds { first, across: (last[0] - first[0] + 1) as usize, starts, seeds }
    }

    /// The seeds of the cell a point of the square is in and of those round it: all whose clump may reach it.
    fn near(&self, x: f32, z: f32) -> impl Iterator<Item = &[f32; 3]> {
        let a = ((x / SEED_CELL).floor() as i32 - self.first[0] - 1) as usize;
        let b = ((z / SEED_CELL).floor() as i32 - self.first[1] - 1) as usize;
        (b..b + 3).flat_map(move |b| {
            let row = b * self.across + a;
            &self.seeds[self.starts[row]..self.starts[row + 3]]
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::mesh;
    use crate::recipe::Recipe;

    /// The test valley with trees that cast shade, and `details` as given.
    fn land_with(details: Value) -> (Land, Props) {
        let mut value = crate::tests::valley_json();
        value["scatter"][0]["canopy"] = json!(2.5);
        value["details"] = details;
        let recipe = Recipe::from_value(value).unwrap();
        let land = Land::shape(&recipe, 3);
        let props = land.scatter(&[]);
        (land, props)
    }

    const SUN: [f32; 3] = [0.5, 0.6, -0.4];

    fn details(land: &Land, props: &Props) -> Details {
        Details::new(land, Some(props), &mesh::appearance(land, Some(props)), SUN)
    }

    fn fern() -> Value {
        json!({ "name": "fern", "model": "fern.json", "density": { "forest": 0.6, "meadow": 0.2 },
                "scale": [0.6, 1.2], "ecology": { "moisture": [0.3, 0.5, 1, 1] },
                "clumps": { "scale": 8, "seeds": 0.01, "radius": [2, 5], "amount": 0.7 } })
    }

    fn sorted(mut pieces: Vec<Piece>) -> Vec<Piece> {
        pieces.sort_by(|a, b| {
            (a.layer, a.position[0], a.position[2]).partial_cmp(&(b.layer, b.position[0], b.position[2])).unwrap()
        });
        pieces
    }

    #[test]
    fn a_square_holds_the_same_pieces_however_the_map_is_cut() {
        let (land, props) = land_with(json!([fern()]));
        let d = details(&land, &props);
        let whole = sorted(d.pieces(&land, [-32, -32], 32, 1.0, |_| true));
        assert!(whole.len() > 50, "{} pieces", whole.len());
        let mut parts = Vec::new();
        for corner in [[-32, -32], [-16, -32], [-32, -16], [-16, -16]] {
            parts.extend(d.pieces(&land, corner, 16, 1.0, |_| true));
        }
        assert_eq!(whole, sorted(parts));
        // Generated again from scratch: the same.
        let again = details(&land, &props);
        assert_eq!(whole, sorted(again.pieces(&land, [-32, -32], 32, 1.0, |_| true)));
    }

    #[test]
    fn a_thinner_set_is_a_subset_ranked_alike() {
        let (land, props) = land_with(json!([fern()]));
        let d = details(&land, &props);
        let full = d.pieces(&land, [-48, -48], 96, 1.0, |_| true);
        let half = d.pieces(&land, [-48, -48], 96, 0.5, |_| true);
        assert!(half.len() < full.len() && !half.is_empty());
        for p in &half {
            let q = full.iter().find(|q| q.position == p.position).expect("in the full set");
            assert!((q.rank * 1.0 - p.rank * 0.5).abs() < 1e-4, "{} vs {}", q.rank, p.rank);
        }
        assert!(full.iter().all(|p| (0.0..1.0).contains(&p.rank)));
    }

    /// Of the pieces of layer 0, the share with a piece of layer 1 within a metre.
    fn mixing(pieces: &[Piece]) -> f32 {
        let (a, b): (Vec<&Piece>, Vec<&Piece>) = pieces.iter().partition(|p| p.layer == 0);
        let near = a
            .iter()
            .filter(|p| {
                b.iter().any(|q| {
                    let (dx, dz) = (p.position[0] - q.position[0], p.position[2] - q.position[2]);
                    dx * dx + dz * dz < 1.0
                })
            })
            .count();
        near as f32 / a.len().max(1) as f32
    }

    #[test]
    fn competing_species_hold_patches_of_their_own() {
        let layer = |name: &str, compete: bool| {
            let mut l = json!({ "name": name, "model": "x.json", "density": { "forest": 1.0, "meadow": 1.0 } });
            if compete {
                l["compete"] = json!({ "group": "floor", "scale": 6 });
            }
            l
        };
        let mixed = {
            let (land, props) = land_with(json!([layer("a", false), layer("b", false)]));
            mixing(&details(&land, &props).pieces(&land, [-48, -48], 96, 1.0, |_| true))
        };
        let (land, props) = land_with(json!([layer("a", true), layer("b", true)]));
        let pieces = details(&land, &props).pieces(&land, [-48, -48], 96, 1.0, |_| true);
        let competing = mixing(&pieces);
        assert!(pieces.iter().any(|p| p.layer == 0) && pieces.iter().any(|p| p.layer == 1));
        assert!(competing < mixed * 0.5, "mixing {competing} competing vs {mixed} not");
    }

    #[test]
    fn edges_taper_and_the_sun_is_followed() {
        let (land, props) = land_with(json!([
            { "name": "sapling", "model": "x.json", "density": { "forest": 0.5, "meadow": 0.5 },
              "scale": [0.2, 0.6], "taper": [2, 12], "ecology": { "trees": [1, 2, 14, 20] } },
            { "name": "flower", "model": "x.json", "density": { "meadow": 2.0, "forest": 2.0 },
              "ecology": { "sun": [0.55, 0.65, 1, 1] } }
        ]));
        let d = details(&land, &props);
        let pieces = d.pieces(&land, [-48, -48], 96, 1.0, |_| true);
        let (mut near, mut far) = (Vec::new(), Vec::new());
        for p in pieces.iter().filter(|p| p.layer == 0) {
            let trees = d.field.trees(p.position[0], p.position[2]);
            assert!((1.0..=20.0).contains(&trees));
            if trees < 5.0 {
                near.push(p.scale)
            } else if trees > 10.0 {
                far.push(p.scale)
            }
        }
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
        assert!(!near.is_empty() && !far.is_empty());
        assert!(mean(&near) > mean(&far) * 1.4, "near {} far {}", mean(&near), mean(&far));
        let flowers: Vec<&Piece> = pieces.iter().filter(|p| p.layer == 1).collect();
        assert!(!flowers.is_empty());
        for p in flowers {
            let site = d.field.site(&land, d.sun, p.position[0], p.position[2]);
            assert!(site.sun >= 0.55, "a flower in the shade: {site:?}");
        }
    }

    #[test]
    fn nothing_loose_lies_on_a_bank_but_what_roots_there_grows() {
        // A stone and a tuft over the valley's steep `rock` zone alone.
        let layers = json!([
            { "name": "stone", "model": "x.json", "pose": "ground", "density": { "rock": 1.0 } },
            { "name": "tuft", "model": "x.json", "density": { "rock": 1.0 } }
        ]);
        let count = |bank: bool| {
            let mut value = crate::tests::valley_json();
            value["details"] = layers.clone();
            value["zones"]["rules"][2]["bank"] = json!(bank);
            let land = Land::shape(&Recipe::from_value(value).unwrap(), 3);
            let props = land.scatter(&[]);
            let pieces = details(&land, &props).pieces(&land, [-48, -48], 96, 1.0, |_| true);
            [0u16, 1].map(|l| pieces.iter().filter(|p| p.layer == l).count())
        };
        let ([stones, tufts], [on_bank, tufts_on_bank]) = (count(false), count(true));
        assert!(stones > 20 && tufts > 20, "{stones} stones, {tufts} tufts on the rock");
        assert_eq!(on_bank, 0, "stones on a bank");
        assert_eq!(tufts_on_bank, tufts, "the tufts on the bank as on the rock");
    }

    #[test]
    fn pigments_paint_only_where_they_are_asked() {
        let mut value = crate::tests::valley_json();
        value["pigments"] = json!([{ "name": "gold", "color": "#d0a040", "amount": 0.8, "zones": { "meadow": 1 },
                                     "patches": { "scale": 10, "stretch": 3, "angle": 30 } }]);
        let painted = Recipe::from_value(value.clone()).unwrap();
        value["pigments"] = json!([]);
        let plain = Recipe::from_value(value.clone()).unwrap();
        let (a, b) = (Land::shape(&painted, 2), Land::shape(&plain, 2));
        let (ca, cb) = (mesh::appearance(&a, None).colors, mesh::appearance(&b, None).colors);
        let meadow = painted.zone("meadow").unwrap() as u8;
        let mut changed = 0;
        for k in 0..ca.len() {
            if ca.data[k] != cb.data[k] {
                assert_eq!(a.zones.data[k], meadow);
                changed += 1;
            }
        }
        assert!(changed > 100, "{changed} samples painted");
        value["pigments"] =
            json!([{ "name": "x", "color": "#ffffff", "amount": 0.5, "ecology": { "sun": [0, 0, 1, 1] } }]);
        assert!(Recipe::from_value(value).unwrap_err().contains("sun"));
    }
}
