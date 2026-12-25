//! A road's land: made in stretches, grown over, met by the far land round it, told a tale and walked by a surveyor
//! (`../../../land.blood`).

use std::sync::Arc;

use integra_kernel::math::Vec3;
use integra_kernel::{Backdrop, Meeting};
use integra_props::Detail;
use integra_setpieces::{Book, Composition, Scene, compose};
use integra_survey::{Kind, Role, Rules, Site, Survey, Thing, survey};
use integra_terrain::mesh::Mesh;
use integra_terrain::{Clearing, Land, Props, Recipe, backdrop};
use serde_json::{Value, json};

use super::{case, mixed};
use crate::{Case, Workload, fixture, param};

pub fn cases() -> Vec<Case> {
    vec![
        case("land.road", "A road's land in its stretches: gorge and meadow, ford and island, pits in the river's bed", "Land::shape", json!({ "seed": 1 }), |p| Box::new(Road::new(p))),
        case("land.grown", "What grows and lies along it, off its trail and its views", "Land::scatter", json!({ "seed": 1 }), |p| Box::new(Grown::new(p))),
        case("land.collar", "The far land's ground round a map, and the collar that meets it", "backdrop::ground", json!({ "seed": 3 }), |p| Box::new(Far::new(p))),
        case("land.tale", "A road told a tale: places found on its land, their trails and things laid out", "integra-setpieces compose", json!({ "seed": 1 }), |p| Box::new(Tale::new(p))),
        case("land.survey", "A road walked there and back, a picture a step, and its land judged", "integra-survey survey", json!({ "seed": 1 }), |p| Box::new(Surveyed::new(p))),
        case("props.bamboo", "A stand of bamboo at full detail: its culms, their branches and leaves", "integra-props build", json!({ "recipe": "bamboo", "seed": 1 }), |p| Box::new(Plant::new(p))),
        case("props.rice", "A bed of ripe rice in rows, tuft by tuft", "integra-props build", json!({ "recipe": "rice-ripe", "seed": 1 }), |p| Box::new(Plant::new(p))),
    ]
}

fn recipe(name: &str) -> Recipe {
    Recipe::from_json(&fixture::text(name)).unwrap()
}

fn seed(p: &Value) -> u64 {
    param(p, "seed") as u64
}

fn floats(sum: u64, xs: &[f32]) -> u64 {
    xs.iter().fold(sum, |sum, x| mixed(sum, u64::from(x.to_bits())))
}

struct Road {
    recipe: Recipe,
    seed: u64,
    last: Option<Land>,
}

impl Road {
    fn new(p: &Value) -> Road {
        Road { recipe: recipe("land/road.json"), seed: seed(p), last: None }
    }
}

impl Workload for Road {
    fn run(&mut self) -> f64 {
        self.last.insert(Land::shape(&self.recipe, self.seed)).ground.heights.data.len() as f64
    }
    fn state(&mut self) -> u64 {
        self.last.as_ref().unwrap().fingerprint()
    }
}

struct Grown {
    land: Land,
    last: Option<Props>,
}

impl Grown {
    fn new(p: &Value) -> Grown {
        Grown { land: Land::shape(&recipe("land/road.json"), seed(p)), last: None }
    }
}

impl Workload for Grown {
    fn run(&mut self) -> f64 {
        self.last.insert(self.land.scatter(&[])).items.len() as f64
    }
    fn state(&mut self) -> u64 {
        self.last.iter().flat_map(|props| &props.items).fold(0, |sum, p| floats(sum, &[p.x, p.y, p.z, p.scale, p.yaw]))
    }
}

struct Far {
    backdrop: Backdrop,
    land: backdrop::Generated,
    last: Vec<Mesh>,
}

/// The map it lies round: a valley.
fn map(x: f32, z: f32) -> (f32, [f32; 3]) {
    (12.0 + 0.12 * x.abs() - 0.04 * z, [0.1 + 0.001 * x.abs(), 0.2, 0.3 + 0.0005 * z.abs()])
}

impl Far {
    fn new(p: &Value) -> Far {
        let backdrop = Backdrop {
            recipe: Box::leak(fixture::text("land/backdrop.json").into_boxed_str()),
            patch: json!({ "shape": { "layers": [{ "name": "hills", "amplitude": 160 }] } }),
            seed: seed(p),
            offset: Vec3::new(4.0, -10.0, -12.0),
            files: |_| None,
            prop_range: 500.0,
            haze: None,
            mist_height: None,
            meets: Some(Meeting { bounds: [-96.0, -96.0, 96.0, 96.0], ground: Arc::new(map), band: 120.0, sink: 2.0, key: 1 }),
            landmarks: Vec::new(),
            falls: Vec::new(),
            coarser: [200.0, 350.0],
            hidden_below: None,
        };
        let land = backdrop::generate(&backdrop).unwrap();
        Far { backdrop, land, last: Vec::new() }
    }
}

impl Workload for Far {
    fn run(&mut self) -> f64 {
        self.last = backdrop::ground(&self.land, &self.backdrop, 1);
        self.last.iter().map(|m| m.indices.len() / 3).sum::<usize>() as f64
    }
    fn state(&mut self) -> u64 {
        self.last.iter().flat_map(|m| &m.vertices).fold(0, |sum, v| {
            floats(floats(floats(floats(sum, &v.position), &v.normal), &v.color), &[v.occlusion])
        })
    }
}

/// A valley with a path through it, its scatter, and the middle of the path but for its ends.
struct Valley {
    land: Land,
    growth: Props,
    road: Vec<[f32; 2]>,
    reserved: Vec<Clearing>,
}

impl Valley {
    fn new(seed: u64) -> Valley {
        let recipe = recipe("setpieces/valley.json");
        let land = Land::shape(&recipe, seed);
        let line = land.course.as_ref().and_then(|c| c.path.clone()).unwrap();
        let at = |s: f32| line.at(s).0;
        let landings = &recipe.shape.path.as_ref().unwrap().landings;
        let reserved: Vec<Clearing> = landings.iter().map(|&[s, radius]| Clearing { x: at(s)[0], z: at(s)[1], radius }).collect();
        let road = (0..=180).map(|k| at(0.08 + 0.84 * k as f32 / 180.0)).collect();
        let growth = land.scatter(&reserved);
        Valley { land, growth, road, reserved }
    }
}

struct Tale {
    of: Valley,
    book: Book,
    seed: u64,
    last: Composition,
}

impl Tale {
    fn new(p: &Value) -> Tale {
        let book = Book::from_json(&fixture::text("setpieces/book.json")).unwrap();
        Tale { of: Valley::new(1), book, seed: seed(p), last: Composition::default() }
    }
}

impl Workload for Tale {
    fn run(&mut self) -> f64 {
        let Valley { land, growth, road, reserved } = &self.of;
        self.last = compose(&Scene { land, growth, road, width: 4.6, reserved, words: &[] }, &self.book, self.seed);
        (self.last.places.len() * 100_000 + self.last.things.len()) as f64
    }
    fn state(&mut self) -> u64 {
        let things = self.last.things.iter().fold(0, |sum, t| floats(floats(sum, &t.at), &[t.turn, t.scale]));
        self.last.clear.iter().fold(things, |sum, disc| floats(sum, disc))
    }
}

struct Surveyed {
    of: Valley,
    kinds: Vec<Kind>,
    things: Vec<Thing>,
    rules: Rules,
    last: Option<Survey>,
}

impl Surveyed {
    fn new(p: &Value) -> Surveyed {
        let of = Valley::new(seed(p));
        let props = &of.growth;
        let kind = |l: &integra_terrain::PropLayer| {
            let role = if l.canopy > 0.0 { Role::Common } else { Role::Beat };
            Kind { name: l.name.clone(), role, hands: false, tree: l.canopy > 0.0, solid: l.solid, spans: false, wet: false, rooted: true, hangs: 0.1, sinks: 0.5 }
        };
        let kinds = props.layers.iter().map(kind).collect();
        let thing = |p: &integra_terrain::Prop| Thing {
            kind: p.layer, at: [p.x, p.y, p.z], height: props.height(p), radius: props.radius(p),
            crown: props.layers[p.layer as usize].canopy * p.scale, place: None,
        };
        let things = props.items.iter().map(thing).collect();
        let rules = serde_json::from_str(&fixture::text("survey/rules.json")).unwrap();
        Surveyed { of, kinds, things, rules, last: None }
    }
}

impl Workload for Surveyed {
    fn run(&mut self) -> f64 {
        let Surveyed { of: Valley { land, road, .. }, kinds, things, rules, .. } = self;
        let site = Site { land, kinds, things, road, ways: &[], woods: &[0] };
        let found = self.last.insert(survey(&site, rules));
        (found.there.news.len() + found.back.news.len()) as f64
    }
    fn state(&mut self) -> u64 {
        let s = self.last.as_ref().unwrap();
        [&s.there, &s.back].iter().fold(floats(0, &[s.ground.bare, s.ground.emptiest, s.ground.woods]), |sum, w| {
            let sum = floats(sum, &[w.quiet.seconds, w.quiet.from, w.landmark, w.planes, w.deep, w.openness[0], w.openness[1]]);
            w.news.iter().fold(sum, |sum, n| floats(sum, &[n.at]))
        })
    }
}

struct Plant {
    recipe: integra_props::Recipe,
    seed: u64,
}

impl Plant {
    fn new(p: &Value) -> Plant {
        let text = fixture::text(&format!("props/{}.json", p["recipe"].as_str().unwrap()));
        Plant { recipe: integra_props::Recipe::from_json(&text).unwrap(), seed: seed(p) }
    }
}

impl Workload for Plant {
    fn run(&mut self) -> f64 {
        integra_props::build(&self.recipe, self.seed, Detail::Full).triangles() as f64
    }
}
