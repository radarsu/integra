//! What the Rust settlement crate plans and draws, as hashes, for every case of `../../settlement/golden_tests.blood` and
//! `../../settlement/drawn_tests.blood`, in the format of `../../settlement/testdata/golden.txt`: three a stage of planning
//! (the ground, the ways, what is built), then what the town is dressed with and what is drawn of it.
//! `--time` prints the milliseconds each step of the largest takes instead, `--of <case>` only the lines of that case,
//! `--case <case> <seed>` only the finished town of that one, `--dump <case> <seed> <stage>` a hash for every thing
//! built by the end of a stage.

mod dressed;
#[cfg(not(feature = "platform"))]
mod libm;
mod trial;

use std::time::Instant;

use integra_settlement::planner::Planner;
use integra_settlement::{Anchor, AnchorKind, Blocks, Building, Form, Hook, Lot, Piece, Planned, Recipe, Settlement, Showroom, Style, What};
use integra_settlement::{compose, draw, enclosure, forms, lots, network, prune, structure};
use integra_spatial::Hull;
use integra_terrain::{Land, patch};
use serde_json::Value;
use trial::Trial;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data");
const OWN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../settlement/testdata");

struct Digest(u64);

impl Digest {
    fn new() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, x: u64) {
        self.0 = (self.0 ^ x).wrapping_mul(0x100_0000_01b3);
    }
    fn words(&mut self, xs: &[u32]) {
        xs.iter().for_each(|&x| self.word(x as u64));
    }
    fn f(&mut self, x: f32) {
        self.word(if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() as u64 });
    }
    fn fs(&mut self, xs: &[f32]) {
        xs.iter().for_each(|&x| self.f(x));
    }
    fn aabb(&mut self, b: &integra_kernel::math::Aabb) {
        self.fs(&b.min.into_array());
        self.fs(&b.max.into_array());
    }
    fn hull(&mut self, h: &Hull) {
        self.aabb(&h.bounds);
        for c in h.cuts() {
            self.fs(&c.normal.into_array());
            self.f(c.offset);
        }
    }
    fn rect(&mut self, r: Option<[f32; 4]>) {
        self.fs(&r.unwrap_or([-1.0; 4]));
    }
}

fn what(w: What) -> [u32; 2] {
    match w {
        What::Archetype(k) => [0, k as u32],
        What::Bridge(k) => [1, k],
        What::Item(k) => [2, k as u32],
        What::Enclosure(k) => [3, k],
        What::Garden(k) => [4, k as u32],
        What::Wall(k) => [5, k],
    }
}

fn form(f: Form) -> u32 {
    match f {
        Form::Raised => 0,
        Form::Garden(k) => 1 + k as u32,
    }
}

fn ground(p: &Planner) -> u64 {
    let mut d = Digest::new();
    d.fs(&p.land.ground.heights.data);
    p.claim.data.iter().for_each(|&c| d.word(c as u64));
    d.fs(&p.graded.data);
    d.words(&p.graded_by.data);
    p.paint.data.iter().for_each(|&c| d.word(c as u64));
    d.0
}

fn ways(p: &Planner) -> u64 {
    let mut d = Digest::new();
    d.fs(&p.core);
    p.exits.iter().for_each(|e| d.fs(e));
    for s in &p.sites {
        d.word(s.resource as u64);
        d.fs(&[s.x, s.y, s.z, s.radius]);
    }
    for (landmark, at, facing) in &p.landmark_sites {
        d.word(*landmark as u64);
        d.fs(at);
        d.word(*facing as u64);
    }
    for r in &p.roads {
        d.word(r.kind as u64);
        d.f(r.width);
        r.points.iter().for_each(|q| d.fs(q));
        r.ways.iter().for_each(|w| d.word(*w as u64));
    }
    d.words(&p.on_road);
    d.fs(&p.road_distance);
    d.fs(&p.centrality);
    d.fs(&p.toll);
    p.inside.iter().chain(&p.gateway).for_each(|&b| d.word(b as u64));
    d.word(p.head.map_or(9, |h| h as u64));
    if let Some(b) = &p.boundary {
        b.points.iter().for_each(|q| d.fs(q));
        b.natural.iter().chain(&b.walled).for_each(|&n| d.word(n as u64));
        for g in &b.gates {
            d.word(g.road as u64);
            d.fs(&g.at);
            d.fs(&g.out);
        }
    }
    d.0
}

/// What is built, one thing after another: `each` is told its kind and what it digests to.
fn things(p: &Planner, each: &mut dyn FnMut(&str, &dyn Fn(&mut Digest))) {
    p.lots.iter().for_each(|l| each("lot", &|d| lot(d, l)));
    p.buildings.iter().for_each(|b| each("building", &|d| building(d, b)));
    p.pieces.iter().for_each(|q| each("piece", &|d| piece(d, q)));
    for w in &p.windows {
        each("window", &|d| {
            d.word(w.piece as u64);
            d.aabb(&w.opening);
            d.fs(&w.out.into_array());
        });
    }
    for s in &p.storeys {
        each("storey", &|d| {
            d.word(s.building as u64);
            d.f(s.floor);
            d.aabb(&s.room);
            if let Some(o) = &s.open {
                d.aabb(o);
            }
        });
    }
    for o in &p.doors {
        each("door", &|d| {
            d.words(&[o.building, o.storey]);
            d.aabb(&o.opening);
            d.fs(&o.out.into_array());
        });
    }
    for s in &p.stairs {
        each("stair", &|d| {
            d.words(&[s.building, s.piece, s.from, s.to]);
            d.fs(&s.foot.into_array());
            d.fs(&s.head.into_array());
            d.f(s.width);
        });
    }
    p.anchors.iter().for_each(|a| each("anchor", &|d| anchor(d, a)));
    p.hooks.iter().for_each(|h| each("hook", &|d| steps(d, h)));
}

fn built(p: &Planner) -> u64 {
    let mut whole = Digest::new();
    things(p, &mut |_, digest| digest(&mut whole));
    whole.0
}

fn lot(d: &mut Digest, l: &Lot) {
    d.fs(&l.footprint);
    d.words(&[l.facing as u32, l.district as u32, l.foundation as u32, l.road, l.building, l.wealth as u32]);
    d.fs(&[l.floor, l.base]);
    d.rect(l.garden);
    d.rect(l.front);
}

fn building(d: &mut Digest, b: &Building) {
    d.words(&what(b.what));
    d.words(&[b.lot, b.facing as u32, b.floors as u32, b.purpose as u32]);
    d.fs(&b.origin);
    d.aabb(&b.bounds);
    for r in [&b.pieces, &b.storeys, &b.doors, &b.stairs, &b.windows] {
        d.words(&[r.start, r.end]);
    }
    d.word(b.stable);
    if let Some(q) = &b.plot {
        d.words(&[q.archetype as u32, q.lot, q.frame.facing as u32, q.foundation as u32, q.raise]);
        d.fs(&[q.width, q.depth, q.base, q.height]);
        d.fs(&q.frame.origin);
    }
    if let Some(h) = b.held {
        d.words(&[h.of, form(h.form)]);
    }
}

fn piece(d: &mut Digest, q: &Piece) {
    d.hull(&q.hull);
    d.words(&[q.material as u32, q.trim as u32, q.building, q.role as u32, q.hidden as u32, q.joined as u32]);
    d.fs(&q.round.unwrap_or([-1.0; 2]));
    q.rests_on.iter().for_each(|&r| d.word(r as u64));
}

fn anchor(d: &mut Digest, a: &Anchor) {
    let (kind, of) = match a.kind {
        AnchorKind::Home => (0, 0),
        AnchorKind::Work(k) => (1, k as u32),
        AnchorKind::Gathering => (2, 0),
        AnchorKind::Pasture => (3, 0),
        AnchorKind::Wild => (4, 0),
    };
    d.words(&[kind, of, a.capacity as u32, a.building]);
    d.fs(&[a.x, a.y, a.z]);
}

fn steps(d: &mut Digest, h: &Hook) {
    if let Some(s) = h.get::<forms::Steps>() {
        d.fs(&s.flight.x);
        d.fs(&[s.flight.foot, s.flight.head, s.flight.y0, s.flight.rise]);
        d.words(&[s.material as u32, s.ramp as u32]);
    }
    if let Some(s) = h.get::<forms::FrontSteps>() {
        d.fs(&s.x);
        d.fs(&[s.head, s.foot, s.bottom, s.rise]);
        d.words(&[s.material as u32, s.ramp as u32]);
    }
}

type Stage = (&'static str, &'static [fn(&mut Planner)]);

/// The planning stages, as `Planner::run` runs them after the core is placed.
const STAGES: [Stage; 16] = [
    ("core", &[|p| network::core_sites(p), |p| lots::hold_spots(p)]),
    ("routes", &[|p| network::routes(p)]),
    ("edge", &[|p| structure::edge(p)]),
    ("exits", &[|p| network::exits(p)]),
    ("gates", &[|p| structure::gates(p)]),
    ("resources", &[|p| network::resources(p)]),
    ("streets", &[
        |p| network::landmark_sites(p),
        |p| structure::rings(p),
        |p| structure::grid(p),
        |p| network::grow(p),
        |p| network::loops(p),
    ]),
    ("views", &[|p| compose::views(p)]),
    ("centrality", &[|p| p.measure_centrality()]),
    ("landmarks", &[|p| lots::landmarks(p), |p| lots::frame(p)]),
    ("wall", &[|p| structure::wall(p)]),
    ("lots", &[|p| lots::frontage(p), |p| prune::prune(p), |p| forms::bridges(p)]),
    ("enclosure", &[|p| enclosure::runs(p)]),
    ("furnish", &[|p| lots::life(p)]),
    ("after-town", &[|p| network::after_town(p)]),
    ("later", &[|p| lots::later(p)]),
];

/// The finished town'\''s fingerprint and its land'\''s.
fn print_finished(of: &str, planned: &Planned) {
    println!("{of} finished {:016x} {:016x}", planned.town.fingerprint(), planned.land.fingerprint());
}

fn read(path: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
}

struct Case {
    name: String,
    land: Value,
    town: Value,
    seed: u64,
    core: Option<[f32; 2]>,
}

fn own(name: &str, patches: &[&str], land: &str, seed: u64, core: Option<[f32; 2]>) -> Case {
    let mut town = read(&format!("{OWN}/{name}.json"));
    for p in patches {
        patch(&mut town, &read(&format!("{OWN}/{p}.json")));
    }
    let name = patches.last().unwrap_or(&name).to_string();
    Case { name, land: read(&format!("{OWN}/{land}.json")), town, seed, core }
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    for name in ["wood", "stone", "water", "sand"] {
        let biome = read(&format!("{DATA}/villages/biomes/{name}.json"));
        let mut over = read(&format!("{DATA}/villages/template.json"))["terrain"]["patch"].take();
        patch(&mut over, &biome["land"]);
        let mut land = read(&format!("{DATA}/terrain/{}.json", biome["terrain"].as_str().unwrap()));
        patch(&mut land, &over);
        let mut town = read(&format!("{DATA}/settlements/village.json"));
        patch(&mut town, &biome["town"]);
        for seed in [3, 8, 21] {
            out.push(Case { name: format!("village/{name}"), land: land.clone(), town: town.clone(), seed, core: None });
        }
    }
    for (level, own_seed) in [("prologue", 7), ("seiryo-ruins", 31), ("walled-pass", 11)] {
        let file = read(&format!("{DATA}/levels/{level}.json"));
        let mut land = read(&format!("{DATA}/terrain/{}.json", file["terrain"]["biome"].as_str().unwrap()));
        patch(&mut land, &file["terrain"]["patch"]);
        for seed in [own_seed, 1, 2] {
            let mut town = read(&format!("{DATA}/settlements/{level}.json"));
            if let Some(over) = file["terrain"].get("settlement_patch") {
                patch(&mut town, over);
            }
            out.push(Case { name: level.to_string(), land: land.clone(), town, seed, core: Some([0.0, 0.0]) });
        }
    }
    for seed in 1..=8 {
        out.push(own("town", &[], "valley", seed, None));
        out.push(own("town", &["pruned"], "valley", seed, None));
        out.push(own("town", &["dressed"], "valley", seed, None));
        out.push(own("town", &["composed"], "valley", seed, None));
        out.push(own("town", &["growing"], "valley", seed, None));
        out.push(own("town", &["growing", "fronted"], "valley", seed, None));
        out.push(own("town", &["structured"], "valley", seed, None));
        let all = ["growing", "fronted", "composed", "structured", "pruned"];
        out.push(Case { name: "everything".into(), ..own("town", &all, "valley", seed, None) });
        out.push(own("hamlet", &[], "valley", seed, Some([0.0, 0.0])));
        out.push(own("hamlet", &["loose"], "valley", seed, Some([0.0, 0.0])));
    }
    // The one with the roofs no other is built with: a flat one asked for a valley, a swept hip gable against a wall.
    out.push(Case { name: "forms".into(), ..own("town", &[], "valley", 14, None) });
    out
}

fn shaped(case: &Case) -> (Recipe, Land) {
    let recipe = Recipe::from_value(case.town.clone()).unwrap_or_else(|e| panic!("{}: {e}", case.name));
    (recipe, Land::shape(&integra_terrain::Recipe::from_value(case.land.clone()).unwrap(), case.seed))
}

/// The least milliseconds of `runs` runs of `work`.
fn best<T>(runs: usize, mut work: impl FnMut() -> T) -> f64 {
    (0..runs)
        .map(|_| {
            let begun = Instant::now();
            std::hint::black_box(work());
            begun.elapsed().as_secs_f64() * 1e3
        })
        .fold(f64::MAX, f64::min)
}

/// The milliseconds planning takes, stage by stage, and drawing: dressed in either style, what is drawn of it built.
fn time(case: &Case) {
    let (recipe, land) = shaped(case);
    let mut least = [f64::MAX; 17];
    for _ in 0..5 {
        let begun = Instant::now();
        let mut last = begun;
        let mut stage = 0;
        let planned = Settlement::plan_with(&land, &recipe, &Blocks, case.seed, case.core, &mut |_| {
            least[stage] = least[stage].min(last.elapsed().as_secs_f64() * 1e3);
            last = Instant::now();
            stage += 1;
        });
        least[16] = least[16].min(begun.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(&planned);
    }
    let named = STAGES.iter().map(|s| s.0).chain(["whole"]).zip(least);
    println!("{} {}: {}", case.name, case.seed, named.map(|(n, t)| format!("{n} {t:.2}")).collect::<Vec<_>>().join(", "));
    for (name, style) in [("blocks", &Blocks as &dyn Style), ("trial", &Trial)] {
        let Planned { town, land } = Settlement::plan(&land, &recipe, style, case.seed, case.core).unwrap();
        let all: Vec<u32> = (0..town.buildings.len() as u32).collect();
        let dressed = town.dress(style, &land, &all);
        let looks = draw::looks(&town);
        let shown = |_: u32| true;
        let told = [
            ("rules", best(5, || town.set_dressing(&land, &all))),
            ("dress", best(3, || town.dress(style, &land, &all))),
            ("each alone", best(3, || all.iter().map(|&b| town.dress(style, &land, &[b]).decor.len()).sum::<usize>())),
            ("fights", best(3, || draw::fights(&town, &dressed, &shown))),
            ("boxes", best(60, || draw::boxes(&town, &dressed, &shown))),
            ("mesh", best(60, || draw::mesh(&town, &dressed, &looks, &shown))),
            ("proxy", best(60, || draw::proxy(&town, &all, &looks, 1.2, &shown))),
        ];
        let told = told.map(|(n, t)| format!("{n} {t:.2}")).join(", ");
        println!("{} {} {name} ({} buildings, {} pieces, {} decor): {told}", case.name, case.seed, all.len(), town.pieces.len(), dressed.decor.len());
    }
}

/// The recipes a showroom is built of and the towns [`Trial`] is built in: each case's with its own seed, but the test
/// town and the one with everything over all of theirs.
fn is_trial(case: &Case) -> bool {
    let first = |k: u64| case.seed == k;
    match case.name.as_str() {
        "town" | "dressed" | "everything" | "forms" => true,
        "prologue" => first(7),
        "seiryo-ruins" => first(31),
        "walled-pass" => first(11),
        name => name.starts_with("village/") && first(3),
    }
}

fn print_showroom(case: &Case, style: &dyn Style, name: &str) {
    let (recipe, _) = shaped(case);
    let shown = Showroom::build(&recipe, style, &[], |town, b, a| Some(format!("{} {}", a.name, town.buildings[b as usize].floors))).unwrap();
    let svg = shown.svg(style, "all of them", |e| e.verdict.clone().unwrap_or_default());
    let mut measured = Digest::new();
    for e in shown.entries.iter().filter(|e| e.building.is_some()) {
        let m = e.measures();
        let storeys = m["storeys"].as_array().unwrap();
        for f in storeys {
            let own = [&f["inside"][0], &f["inside"][1], &f["area"], &f["ceiling"], &f["open"]];
            measured.fs(&own.map(|v| v.as_f64().unwrap() as f32));
        }
        measured.words(&["stairs", "doors", "windows"].map(|k| m[k].as_u64().unwrap() as u32));
        measured.f(m["height"].as_f64().unwrap() as f32);
    }
    let mut drawn = Digest::new();
    svg.bytes().for_each(|b| drawn.word(b as u64));
    println!("showroom/{name}/{} {} showroom {:016x} {:016x}", case.name, case.seed, drawn.0, measured.0);
}

/// Its planning, stage by stage, then dressed and drawn; and again in [`Trial`]'s style, form by form.
fn print_case(case: &Case, part: &str) {
    let of = format!("{} {}", case.name, case.seed);
    let (recipe, land) = shaped(case);
    if part != "drawn" {
        let mut p = Planner::new(&land, &recipe, &Blocks, case.seed);
        network::place_core(&mut p, case.core);
        for (name, steps) in STAGES {
            steps.iter().for_each(|step| step(&mut p));
            println!("{of} {name} {:016x} {:016x} {:016x}", ground(&p), ways(&p), built(&p));
        }
    }
    let planned = Settlement::plan(&land, &recipe, &Blocks, case.seed, case.core).unwrap();
    print_finished(&of, &planned);
    dressed::print(&of, &planned, &Blocks);
    if is_trial(case) {
        let of = format!("trial/{of}");
        let planned = Settlement::plan(&land, &recipe, &Trial, case.seed, case.core).unwrap();
        print_finished(&of, &planned);
        dressed::print(&of, &planned, &Trial);
        dressed::print_forms(&of, &planned, &Trial, &trial::form_of);
        if !matches!(case.name.as_str(), "town" | "dressed" | "forms") && (case.name != "everything" || case.seed == 1) {
            print_showroom(case, &Blocks, "blocks");
            print_showroom(case, &Trial, "trial");
        }
    }
}

/// A hash for every thing built by the end of `stage`.
fn dump(case: &Case, stage: &str) {
    let (recipe, land) = shaped(case);
    let mut p = Planner::new(&land, &recipe, &Blocks, case.seed);
    network::place_core(&mut p, case.core);
    let end = STAGES.iter().position(|s| s.0 == stage).unwrap();
    STAGES[..=end].iter().for_each(|(_, steps)| steps.iter().for_each(|step| step(&mut p)));
    let mut counts = std::collections::HashMap::<String, usize>::new();
    things(&p, &mut |kind, digest| {
        let mut d = Digest::new();
        digest(&mut d);
        let k = counts.entry(kind.to_string()).or_default();
        println!("{kind} {k} {:016x}", d.0);
        *k += 1;
    });
}

fn print_crossing() {
    let recipe = Recipe::from_value(read(&format!("{OWN}/crossing.json"))).unwrap();
    let planned = Settlement::plan(&lake(), &recipe, &Blocks, 1, Some([55.0, 55.0])).unwrap();
    print_finished("crossing 1", &planned);
    dressed::print("crossing 1", &planned, &Blocks);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let cases = cases();
    match args[..] {
        [] => {
            cases.iter().for_each(|c| print_case(c, "all"));
            print_crossing();
        }
        // One name's, to have them all from several processes at once.
        ["--of", "crossing"] => print_crossing(),
        ["--of", name] => cases.iter().filter(|c| c.name == name).for_each(|c| print_case(c, "all")),
        ["--time"] => cases.iter().filter(|c| c.name == "village/wood").for_each(time),
        ["--case", name, seed] => cases.iter().filter(|c| c.name == name && c.seed.to_string() == seed).for_each(|c| print_case(c, "drawn")),
        ["--dump", name, seed, stage] => cases.iter().filter(|c| c.name == name && c.seed.to_string() == seed).for_each(|c| dump(c, stage)),
        _ => panic!("what is {args:?}?"),
    }
}

/// A round lake in a cone of land, 30 m out from the middle to its shore.
fn lake() -> Land {
    let recipe = integra_terrain::Recipe::from_value(read(&format!("{OWN}/lake.json"))).unwrap();
    Land::shape_fitted(&recipe, 1, &|ground, _| {
        for j in 0..ground.heights.nz {
            for i in 0..ground.heights.nx {
                let [x, z] = ground.frame.position(i, j);
                ground.heights.set(i, j, ((x * x + z * z).sqrt() - 30.0) * 0.06);
            }
        }
    }, &|_, _| false)
}
