//! What the Rust set pieces crate tells along the roads of `../../setpieces/golden_tests.blood`, in the format of
//! `../../setpieces/testdata/golden.txt`: the tale, one hash a place, the ground kept clear, how much of the road is called
//! along, what stands nowhere and why. `--told` writes one whole composition as JSON (`testdata/told.json`), `--time` the
//! milliseconds each case's tellings take.

use std::time::Instant;

use integra_setpieces::{Book, Composition, Scene, compose};
use integra_terrain::{Clearing, Land, Props, Recipe, patch};
use serde_json::{Map, Value, json};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data");
const OWN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../setpieces/testdata");
const WIDTH: f32 = 4.6;

struct Digest(u64);

impl Digest {
    fn new() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, x: u64) {
        self.0 = (self.0 ^ x).wrapping_mul(0x100_0000_01b3);
    }
    fn fs(&mut self, xs: &[f32]) {
        xs.iter().for_each(|x| self.word(x.to_bits() as u64));
    }
    fn text(&mut self, s: &str) {
        s.bytes().for_each(|b| self.word(b as u64));
        self.word(0x100);
    }
}

fn read(path: &str) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

struct Valley {
    land: Land,
    growth: Props,
    road: Vec<[f32; 2]>,
    reserved: Vec<Clearing>,
}

/// The land of a recipe, its road the middle of its path but for the ends, its landings reserved.
fn along_its_path(recipe: Value, seed: u64) -> Valley {
    let recipe = Recipe::from_json(&recipe.to_string()).unwrap_or_else(|e| panic!("{e}"));
    let land = Land::shape(&recipe, seed);
    let line = land.course.as_ref().and_then(|c| c.path.clone()).expect("a path is laid");
    let at = |s: f32| line.at(s).0;
    let landings = &recipe.shape.path.as_ref().expect("it has a path").landings;
    let reserved: Vec<Clearing> =
        landings.iter().map(|&[s, radius]| Clearing { x: at(s)[0], z: at(s)[1], radius }).collect();
    let road = (0..=180).map(|k| at(0.08 + 0.84 * k as f32 / 180.0)).collect();
    let growth = land.scatter(&reserved);
    Valley { land, growth, road, reserved }
}

fn valley(seed: u64, cell: f32) -> Valley {
    let mut recipe = read(&format!("{OWN}/valley.json"));
    patch(&mut recipe, &json!({ "cell": cell }));
    along_its_path(recipe, seed)
}

fn hills() -> Valley {
    let recipe = Recipe::from_json(&read(&format!("{OWN}/hills.json")).to_string()).expect("a recipe");
    let land = Land::shape(&recipe, 7);
    let growth = land.scatter(&[]);
    let road = vec![[0.0, -130.0], [20.0, -70.0], [-10.0, 0.0], [15.0, 60.0], [0.0, 130.0]];
    Valley { land, growth, road, reserved: Vec::new() }
}

/// A road that comes in over the map's edge, crosses itself and has a point twice.
fn wandering() -> Valley {
    let mut v = valley(1, 1.0);
    let [x0, z0, x1, z1] = v.land.frame().bounds();
    v.road = vec![[x0 - 40.0, z0 - 20.0], [0.0, z0 + 60.0], [0.0, z0 + 60.0], [x1 - 30.0, 0.0], [0.0, 30.0]];
    v.road.extend([[x0 + 30.0, 0.0], [10.0, z0 + 100.0], [0.0, z1 + 30.0]]);
    v
}

/// The road of the archetype `name`, 640 m long.
fn territory(name: &str) -> Valley {
    let own = |list: &Value, over: Value| {
        let mut list = list.as_array().unwrap().clone();
        list.iter_mut().for_each(|v| patch(v, &over));
        list
    };
    let archetype = read(&format!("{DATA}/territories/archetypes/{name}.json"));
    let mut v = read(&format!("{DATA}/terrain/wood-valley.json"));
    patch(&mut v, &read(&format!("{DATA}/levels/territory.json"))["terrain"]["patch"]);
    patch(&mut v, &archetype["recipe"]);
    patch(&mut v, &json!({
        "size": [archetype["width"], 640],
        "shape": { "path": { "landings": [[0.05, 12], [0.35, 10], [0.65, 10], [0.95, 12]] } },
        "zones": { "rules": own(&archetype["zones"], json!({ "paint": null, "turf": null, "colors": ["#446633", "#778855"] })) },
        "scatter": own(&archetype["scatter"], json!({ "as": null })),
        "cover": null, "details": null, "pigments": null
    }));
    along_its_path(v, 5)
}

fn book_json() -> Value {
    read(&format!("{OWN}/book.json"))
}

/// The book with arches over its forgotten shrine's trail, others wading beside its boats, its kiln on level ground alone, a
/// road that is to be called along and never quiet.
fn rewritten() -> Value {
    let mut b = book_json();
    b["things"]["arch"] = json!({ "size": [4, 3.6, 0.6], "spans": true });
    b["things"]["post"] = json!({ "size": [4, 3.6, 0.6], "wades": 1.5 });
    b["things"]["kiln"]["sinks"] = json!(0.2);
    b["pieces"][10]["parts"][1] = json!({
        "name": "arches", "things": { "arch": 1 }, "lay": { "over": { "every": 4 } }, "count": [1, 9], "faces": "row"
    });
    b["pieces"][6]["parts"][1]["things"] = json!({ "post": 1, "boat": 1 });
    b["pace"]["calling"] = json!(1.0);
    b["pace"]["landmarks"] = json!([1, 3]);
    b["pace"]["quiet"] = json!(9.0);
    b
}

/// The game's book, put together of its files: what a thing is made of is the game's, the room it takes the book's.
fn game_book() -> Value {
    let dir = format!("{DATA}/territories/setpieces");
    let mut bodies = Map::new();
    for (name, thing) in read(&format!("{dir}/things.json"))["things"].as_object().unwrap() {
        let held = ["size", "square", "spans", "wades", "sinks", "room"];
        let body = held.iter().filter_map(|&f| Some((f.to_string(), thing.get(f)?.clone())));
        bodies.insert(name.clone(), Value::Object(body.collect()));
    }
    let mut pieces = Vec::new();
    for file in ["devotion", "nature", "war", "work"] {
        pieces.extend(read(&format!("{dir}/pieces/{file}.json"))["pieces"].as_array().unwrap().clone());
    }
    let mut whole = read(&format!("{dir}/pace.json"));
    whole["things"] = Value::Object(bodies);
    whole["pieces"] = Value::Array(pieces);
    whole["tales"] = read(&format!("{dir}/tales.json"))["tales"].take();
    whole
}

struct Case {
    name: &'static str,
    valley: Valley,
    book: Book,
    words: Vec<&'static str>,
    seeds: u64,
}

impl Case {
    fn told(&self, seed: u64) -> Composition {
        let Valley { land, growth, road, reserved } = &self.valley;
        compose(&Scene { land, growth, road, width: WIDTH, reserved, words: &self.words }, &self.book, seed)
    }
}

fn cases() -> Vec<Case> {
    let case = |name, valley, book: Value, seeds| {
        let book = Book::from_value(book).unwrap_or_else(|e| panic!("{name}: {e}"));
        Case { name, valley, book, words: Vec::new(), seeds }
    };
    let mut out = vec![
        case("hills", hills(), book_json(), 4),
        case("valley", valley(1, 1.0), book_json(), 12),
        case("another", valley(2, 1.0), book_json(), 12),
        case("coarse", valley(4, 2.0), book_json(), 3),
        case("wandering", wandering(), book_json(), 6),
        case("rewritten", valley(2, 1.0), rewritten(), 12),
    ];
    for name in ["bamboo-forest", "gorge-river", "marsh"] {
        let told = case(name, territory(name), game_book(), 3);
        out.push(Case { words: vec![name, "wood"], ..told });
    }
    out
}

/// Everything standing in place `n`, and the trail to it.
fn place(c: &Composition, n: usize) -> u64 {
    let mut d = Digest::new();
    let p = &c.places[n];
    d.fs(&p.at);
    d.fs(&[p.turn, p.radius, p.along, p.off, p.score]);
    p.why.iter().for_each(|w| d.text(&w.to_string()));
    for t in c.things.iter().filter(|t| t.place == n) {
        d.text(&t.name);
        d.text(&t.part);
        d.fs(&t.at);
        d.fs(&[t.turn, t.scale]);
    }
    for t in c.trails.iter().filter(|t| t.place == n) {
        d.text(&t.way);
        d.fs(&[t.width]);
        t.through.iter().for_each(|p| d.fs(p));
    }
    d.0
}

fn print(of: &str, c: &Composition) {
    println!("{of} tale {}", c.tale.as_deref().unwrap_or("-"));
    for (n, p) in c.places.iter().enumerate() {
        println!("{of} {} {:016x}", p.piece, place(c, n));
    }
    let mut clear = Digest::new();
    c.clear.iter().for_each(|k| clear.fs(k));
    println!("{of} clear {:016x}", clear.0);
    println!("{of} called {:08x}", c.called.to_bits());
    c.missed.iter().for_each(|m| println!("{of} missed {}: {}", m.piece, m.why));
    c.untold.iter().for_each(|t| println!("{of} untold {t}"));
}

fn main() {
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("--told") {
        let book = Book::from_value(book_json()).expect("the book");
        let case = Case { name: "valley", valley: valley(1, 1.0), book, words: Vec::new(), seeds: 1 };
        println!("{}", serde_json::to_string(&case.told(1)).expect("plain data"));
        return;
    }
    for case in cases() {
        if arg.as_deref() == Some("--time") {
            let start = Instant::now();
            let places: usize = (0..case.seeds).map(|seed| case.told(seed).places.len()).sum();
            let ms = start.elapsed().as_secs_f64() * 1e3 / case.seeds as f64;
            println!("{:14} {ms:8.2} ms a telling, {places} places in {}", case.name, case.seeds);
            continue;
        }
        for seed in 0..case.seeds {
            print(&format!("{} {seed}", case.name), &case.told(seed));
        }
    }
}
