//! A settlement planned, and rays against boxes (`../../../ground.blood`).

use integra_math::random::Rng;
use integra_math::ray;
use integra_settlement::{Blocks, Planned, Recipe, Settlement};
use integra_terrain::Land;
use serde_json::{Value, json};

use super::{case, checked, mixed};
use crate::{Case, Workload, fixture, param};

pub fn cases() -> Vec<Case> {
    vec![
        case("ground.town", "A town planned on its land", "Settlement::plan", json!({ "recipe": "town", "seed": 3, "centred": false }), |p| Box::new(Town::new(p))),
        case("ground.hamlet", "A hamlet planned on the same", "Settlement::plan", json!({ "recipe": "hamlet", "seed": 3, "centred": true }), |p| Box::new(Town::new(p))),
        case("ground.dress", "The town dressed: its doors, windows and what hangs on its walls", "Settlement::dress", json!({ "recipe": "dressed", "over": "town", "seed": 3, "centred": false }), |p| Box::new(Dressed(Town::new(p).plan()))),
        case("ground.ray_box", "4,096 rays against a box each", "ray::intersect", json!({ "rays": 4096, "idle": false }), |p| Box::new(Rays::new(p))),
        case("ground.ray_box_axis", "The same, half of them along an axis", "ray::intersect", json!({ "rays": 4096, "idle": true }), |p| Box::new(Rays::new(p))),
    ]
}

fn read(name: &str) -> Value {
    serde_json::from_str(&fixture::text(&format!("settlement/{name}.json"))).unwrap()
}

struct Town {
    land: Land,
    recipe: Recipe,
    seed: u64,
    core: Option<[f32; 2]>,
}

impl Town {
    fn new(p: &Value) -> Town {
        let name = p["recipe"].as_str().unwrap();
        let recipe = match p["over"].as_str() {
            None => read(name),
            Some(under) => {
                let mut recipe = read(under);
                integra_terrain::patch(&mut recipe, &read(name));
                recipe
            }
        };
        let seed = param(p, "seed") as u64;
        let core = p["centred"].as_bool().unwrap().then_some([0.0, 0.0]);
        let land = Land::shape(&integra_terrain::Recipe::from_value(read("valley")).unwrap(), seed);
        Town { land, recipe: Recipe::from_value(recipe).unwrap(), seed, core }
    }

    fn plan(&self) -> Planned {
        Settlement::plan(&self.land, &self.recipe, &Blocks, self.seed, self.core).unwrap()
    }
}

impl Workload for Town {
    fn run(&mut self) -> f64 {
        let Planned { town, .. } = self.plan();
        (town.buildings.len() * 100_000 + town.pieces.len()) as f64
    }
}

struct Dressed(Planned);
impl Workload for Dressed {
    fn run(&mut self) -> f64 {
        let Planned { town, land } = &self.0;
        let all: Vec<u32> = (0..town.buildings.len() as u32).collect();
        town.dress(&Blocks, land, &all).decor.len() as f64
    }
}

struct Rays {
    of: Vec<[[f32; 3]; 4]>,
}

impl Rays {
    fn new(p: &Value) -> Rays {
        let mut r = Rng::seeded(6);
        let idle = p["idle"].as_bool().unwrap();
        let mut three = |low: f32, high: f32| [r.range(low, high), r.range(low, high), r.range(low, high)];
        let of = (0..param(p, "rays"))
            .map(|i| {
                let (low, size, from, mut dir) = (three(-10.0, 8.0), three(0.5, 6.0), three(-14.0, 14.0), three(-1.0, 1.0));
                if idle && i % 2 == 0 {
                    dir[i / 2 % 3] = 0.0;
                }
                [low, [low[0] + size[0], low[1] + size[1], low[2] + size[2]], from, dir]
            })
            .collect();
        Rays { of }
    }
}

impl Workload for Rays {
    fn run(&mut self) -> f64 {
        checked(self.of.iter().fold(0, |sum, &[low, high, from, dir]| match ray::intersect(low, high, from, dir) {
            None => sum.wrapping_add(1),
            Some((enter, exit)) => mixed(sum, u64::from(enter.to_bits()) << 32 | u64::from(exit.to_bits())),
        }))
    }
}
