//! What the Rust terrain crate generates, as one hash a stage for every case of
//! `../../terrain/golden_tests.blood`, in the format of `../../terrain/testdata/golden.txt`.
//! `--time` prints the milliseconds each stage takes instead.

mod looks;

use std::time::Instant;

use integra_terrain::course::{Course, Line, Ways};
use integra_terrain::num::{derive, salt};
use integra_terrain::{Frame, Grid, Land, Recipe};
use integra_terrain::{climate, ecology, erosion, evolve, noise, num, path, patch, pond, river, shape, site, streams, water, zones};
use serde_json::Value;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data");
const OWN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../terrain/testdata");

struct Digest(u64);

impl Digest {
    pub fn new() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, x: u64) {
        self.0 = (self.0 ^ x).wrapping_mul(0x100_0000_01b3);
    }
    fn f(&mut self, x: f32) {
        self.word(if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() as u64 });
    }
    fn fs(&mut self, xs: &[f32]) {
        xs.iter().for_each(|&x| self.f(x));
    }
    fn line(&mut self, line: &Line) {
        line.points.iter().for_each(|p| self.fs(p));
        self.fs(&line.s);
    }
    fn pools(&mut self, pools: &Grid<u16>) {
        pools.data.iter().for_each(|&p| self.word(p as u64));
    }
}

fn floats(xs: &[f32]) -> u64 {
    let mut d = Digest::new();
    d.fs(xs);
    d.0
}

fn read(path: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
}

/// The lands of the game's levels, and what is drawn round them: each a biome under the level's patch.
const LEVELS: [(&str, &str, u64); 7] = [
    ("prologue", "terrain", 7),
    ("seiryo-ruins", "terrain", 31),
    ("walled-pass", "terrain", 11),
    ("prologue", "backdrop", 11),
    ("seiryo-ruins", "backdrop", 7),
    ("training-grounds", "backdrop", 21),
    ("twin-islands", "backdrop", 8),
];

/// Every case: a name, its recipe and its seed.
fn cases() -> Vec<(String, Recipe, u64)> {
    let mut out = Vec::new();
    let recipe = |name: &str, v: Value| Recipe::from_value(v).unwrap_or_else(|e| panic!("{name}: {e}"));
    for name in ["wood-valley", "stone-crags", "water-lagoon", "sand-oasis", "backdrops/wood", "backdrops/stone", "backdrops/water", "backdrops/sand", "backdrops/summit"] {
        out.push((name.to_string(), recipe(name, read(&format!("{DATA}/terrain/{name}.json"))), 7));
    }
    for name in ["wood", "stone", "water", "sand"] {
        let biome = read(&format!("{DATA}/villages/biomes/{name}.json"));
        let mut over = read(&format!("{DATA}/villages/template.json"))["terrain"]["patch"].take();
        patch(&mut over, &biome["land"]);
        let mut v = read(&format!("{DATA}/terrain/{}.json", biome["terrain"].as_str().unwrap()));
        patch(&mut v, &over);
        out.push((format!("villages/{name}"), recipe(name, v), 3));
    }
    // An archetype's own zones and layers, but for what only the game reads of them (whose look they are drawn as).
    let own = |list: &Value, over: Value| -> Vec<Value> {
        let mut list = list.as_array().unwrap().clone();
        list.iter_mut().for_each(|v| patch(v, &over));
        list
    };
    for name in ["bamboo-forest", "gorge-river", "high-pass", "marsh", "mesa-bridges", "terraced-hills"] {
        let archetype = read(&format!("{DATA}/territories/archetypes/{name}.json"));
        let mut v = read(&format!("{DATA}/terrain/wood-valley.json"));
        patch(&mut v, &read(&format!("{DATA}/levels/territory.json"))["terrain"]["patch"]);
        patch(&mut v, &archetype["recipe"]);
        patch(&mut v, &serde_json::json!({
            "size": [archetype["width"], 640],
            "shape": { "path": { "landings": [[0.05, 12], [0.35, 10], [0.65, 10], [0.95, 12]] } },
            "zones": { "rules": own(&archetype["zones"], serde_json::json!({ "paint": null, "turf": null, "colors": ["#446633", "#778855"] })) },
            "scatter": own(&archetype["scatter"], serde_json::json!({ "as": null })),
            "cover": null, "details": null, "pigments": null
        }));
        out.push((format!("territories/{name}"), recipe(name, v), 5));
    }
    for (level, part, seed) in LEVELS {
        let level_file = read(&format!("{DATA}/levels/{level}.json"));
        let part_of = &level_file[part];
        let mut v = read(&format!("{DATA}/terrain/{}.json", part_of["biome"].as_str().unwrap()));
        patch(&mut v, &part_of["patch"]);
        let name = format!("levels/{level}/{part}");
        out.push((name.clone(), recipe(&name, v), seed));
    }
    for (name, over, seed) in [
        ("valley", None, 1), ("valley", None, 2), ("course", None, 1), ("course", None, 2),
        ("valley", Some("worn"), 1), ("valley", Some("worn"), 4), ("valley", Some("gullied"), 1), ("course", Some("farmed"), 1),
        ("course", Some("farmed"), 6), ("road", None, 1), ("road", None, 4),
    ] {
        let mut v = read(&format!("{OWN}/{name}.json"));
        if let Some(p) = over {
            patch(&mut v, &read(&format!("{OWN}/{p}.json")));
        }
        out.push((over.unwrap_or(name).to_string(), recipe(name, v), seed));
    }
    out
}

/// Every stage of a case, told to `stage` as it is done: its name and what it hashes to (found only
/// if asked for).
fn generate(recipe: &Recipe, seed: u64, stage: &mut dyn FnMut(&str, &mut dyn FnMut() -> u64)) {
    let frame = Frame::centred(recipe.size, recipe.cell);
    let (mut course, mut ways) = match &recipe.shape.course {
        Some(c) => {
            let (course, ways) = Course::new(c, &recipe.shape, frame, derive(seed, salt("course")));
            (Some(course), ways)
        }
        None => (None, Ways::default()),
    };
    if let Some(c) = &course {
        stage("pace", &mut || {
            let (mut d, p) = (Digest::new(), &c.pace);
            for l in &p.laid {
                d.word(l.kind.map_or(0xffff, u64::from));
                d.fs(&[l.from, l.to]);
            }
            for row in [&p.walls, &p.side, &p.water, &p.away, &p.island, &p.aside, &p.fords] {
                d.fs(row);
            }
            d.0
        });
        stage("ways", &mut || {
            let mut d = Digest::new();
            for w in [&ways.path, &ways.river].into_iter().flatten() {
                d.line(&w.line);
                d.fs(&w.half);
                w.near.iter().for_each(|n| d.fs(&[n.along, n.across, n.distance]));
            }
            d.0
        });
        stage("views", &mut || {
            let mut d = Digest::new();
            for v in &c.views {
                d.word(u64::from(v.stretch));
                v.hull.iter().for_each(|p| d.fs(p));
                d.f(v.beside);
            }
            c.view.iter().for_each(|v| d.fs(&v.data));
            d.0
        });
        stage("course", &mut || {
            let mut d = Digest::new();
            d.line(&c.line);
            d.fs(&c.width);
            for p in &c.pockets {
                p.points.iter().for_each(|p| d.fs(p));
                d.fs(&p.half);
            }
            for g in [&c.along, &c.across, &c.beyond, &c.profile, &c.steps] {
                d.fs(&g.data);
            }
            d.0
        });
    }
    let mut ground = shape::shape(recipe, frame, derive(seed, salt("shape")), course.as_ref());
    stage("shape", &mut || floats(&ground.heights.data));
    let mut runs = Vec::new();
    if let (Some(spec), Some(way), Some(c)) = (&recipe.shape.river, &ways.river, &course) {
        runs = river::grade(&mut ground, spec, way, c);
        stage("graded", &mut || {
            let mut d = Digest::new();
            d.fs(&ground.heights.data);
            runs.iter().for_each(|&k| d.word(k as u64));
            d.0
        });
    }
    if let Some(spec) = &recipe.evolve {
        evolve::evolve(&mut ground, spec, recipe.climate.as_ref(), course.as_ref(), None, derive(seed, salt("evolve")));
        stage("evolve", &mut || floats(&ground.heights.data));
    }
    let weather = derive(seed, salt("erosion"));
    erosion::droplets(&mut ground, &recipe.erosion, weather);
    stage("droplets", &mut || floats(&ground.heights.data));
    erosion::thermal(&mut ground, &recipe.erosion);
    stage("thermal", &mut || floats(&ground.heights.data));
    erosion::gullies(&mut ground, &recipe.erosion, weather);
    stage("gullies", &mut || floats(&ground.heights.data));
    let mut terraced = shape::late(&mut ground, recipe, derive(seed, salt("shape")), course.as_ref());
    stage("late", &mut || {
        let mut d = Digest::new();
        d.fs(&ground.heights.data);
        terraced.iter().for_each(|t| d.fs(&t.data));
        d.0
    });
    if let Some(basins) = &recipe.shape.basins {
        shape::carve_basins(&mut ground, basins, derive(seed, salt("basins")));
        stage("basins", &mut || floats(&ground.heights.data));
    }
    let mut trail = None;
    if let (Some(spec), Some(way), Some(c)) = (&recipe.shape.path, ways.path.take(), course.as_mut()) {
        trail = Some((spec, path::lay(&mut ground, spec, way, c, derive(seed, salt("path")))));
        stage("path", &mut || {
            let mut d = Digest::new();
            d.fs(&ground.heights.data);
            d.line(c.path.as_ref().unwrap());
            d.fs(&c.path_distance.as_ref().unwrap().data);
            d.0
        });
    }
    if let (Some(spec), Some(way), Some(c)) = (&recipe.shape.river, ways.river.take(), course.as_mut()) {
        river::carve(&mut ground, spec, way, &runs, c, recipe.shape.path.as_ref().map_or(0.0, |p| p.width * 0.5));
        stage("river", &mut || {
            let mut d = Digest::new();
            d.fs(&ground.heights.data);
            let r = c.river.as_ref().unwrap();
            d.line(&r.line);
            d.pools(&r.pools);
            d.fs(&r.levels);
            d.fs(&r.surface);
            d.0
        });
    }
    let mut pond = None;
    if let (Some(spec), Some(c)) = (&recipe.shape.pond, course.as_mut()) {
        let landings = recipe.shape.path.as_ref().map_or(&[][..], |p| p.landings.as_slice());
        pond = pond::carve(&mut ground, spec, c, landings, derive(seed, salt("pond")));
        stage("pond", &mut || {
            let mut d = Digest::new();
            d.fs(&ground.heights.data);
            d.fs(&c.pond.unwrap_or([-1.0; 3]));
            if let Some(p) = &pond {
                d.word(p.middle as u64);
                d.f(p.level);
                d.pools(&p.under);
            }
            d.0
        });
    }
    let network = recipe.streams.as_ref().map(|s| streams::lay(&mut ground, s, &recipe.water, derive(seed, salt("streams"))));
    if let Some(n) = &network {
        stage("streams", &mut || {
            let mut d = Digest::new();
            d.fs(&ground.heights.data);
            for s in &n.streams {
                s.points.iter().for_each(|p| d.fs(p));
                d.fs(&s.flow);
                d.fs(&s.surface);
                d.fs(&s.width);
            }
            d.pools(&n.pools);
            d.fs(&n.levels);
            d.0
        });
    }
    let r = course.as_ref().and_then(|c| c.river.as_ref());
    if let Some(cut) = &mut terraced {
        let carved = [r.map(|r| &r.pools), network.as_ref().map(|s| &s.pools), pond.as_ref().map(|p| &p.under)];
        for pools in carved.into_iter().flatten() {
            cut.data.iter_mut().zip(&pools.data).filter(|(_, p)| **p != 0).for_each(|(c, _)| *c = 0.0);
        }
    }
    let trail = trail.as_ref().map(|(spec, laid)| (*spec, laid));
    let mut hydrology = water::hydrology(&mut ground, &recipe.water, r, network.as_ref(), pond.as_ref(), trail);
    if let (Some(cut), Some(bed)) = (&terraced, recipe.shape.terraces.iter().filter_map(|t| t.bed).reduce(num::min)) {
        water::puddle(&mut ground, &mut hydrology, cut, bed);
    }
    stage("water", &mut || {
        let mut d = Digest::new();
        d.fs(&ground.heights.data);
        d.pools(&hydrology.lake);
        for l in &hydrology.lakes {
            d.fs(&[l.level, l.area, l.depth, l.centre[0], l.centre[1]]);
            d.word(l.samples as u64);
        }
        d.fs(&hydrology.flow.data);
        d.fs(&hydrology.shore.data);
        d.0
    });
    let mut slope = Grid::new(frame.nx, frame.nz, 0.0f32);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            slope.set(i, j, ground.slope(i, j));
        }
    }
    stage("slope", &mut || floats(&slope.data));
    let rain = recipe.climate.as_ref().map(|c| climate::rain_over(c, &ground));
    if let Some(r) = &rain {
        stage("rain", &mut || floats(&r.data));
    }
    let climate = recipe.climate.as_ref().zip(rain.as_ref());
    let moisture = zones::moisture(&recipe.moisture, &ground, &slope, &hydrology, climate, derive(seed, salt("moisture")));
    stage("moisture", &mut || floats(&moisture.data));
    let lay = zones::Lay {
        ground: &ground, slope: &slope, moisture: &moisture, water: &hydrology, course: course.as_ref(), terraced: terraced.as_ref(),
    };
    let zoned = zones::classify(recipe, &lay, derive(seed, salt("zones")));
    stage("zones", &mut || {
        let mut d = Digest::new();
        zoned.data.iter().for_each(|&z| d.word(z as u64));
        d.0
    });
    if let Some(r) = &recipe.ramp {
        let ramp = zones::ramp(r, frame, course.as_ref(), derive(seed, salt("ramp")));
        stage("ramp", &mut || floats(&ramp.data));
    }
}

/// What is asked of a finished land.
fn questions(land: &Land) -> Vec<(&'static str, u64)> {
    let [x0, z0, x1, z1] = land.frame().bounds();
    let mut rng = integra_math::random::Rng::seeded(99);
    let mut at = Digest::new();
    let mut footing = Digest::new();
    for k in 0..4000 {
        let (x, z) = (rng.range(x0 - 5.0, x1 + 5.0), rng.range(z0 - 5.0, z1 + 5.0));
        let s = land.surface_at(x, z);
        at.fs(&[s.ground, s.height, s.water.unwrap_or(-1.0), land.ramp_at(x, z), land.along_at(x, z)]);
        at.word(land.lake_at(x, z).unwrap_or(0) as u64);
        at.word(land.zone_at(x, z) as u64);
        let over = land.over([x, z, x + rng.range(0.0, 9.0), z + 3.0]);
        at.word(over.zones);
        at.word(over.lake as u64);
        let dir = integra_kernel::math::Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.8, 0.1), rng.range(-1.0, 1.0));
        let from = integra_kernel::math::Vec3::new(x, s.height + rng.range(-0.5, 20.0), z);
        at.f(land.raycast(from, dir, 60.0).unwrap_or(-1.0));
        if k % 20 == 0 {
            let f = site::footing(land, x, z, rng.range(2.0, 8.0), 0.4, k % 40 == 0);
            footing.fs(&[f.level, f.plane[0], f.plane[1], f.plane[2], f.rough, f.edge, f.height(x + 1.0, z - 2.0)]);
        }
    }
    let mut sites = Digest::new();
    for pick in [site::Pick::Spread, site::Pick::Random, site::Pick::Toward([x0, z1])] {
        let query = site::SiteQuery { radius: 3.0, max_slope: 0.4, max_rise: 1.6, pick, avoid: vec![([0.0, 0.0], 15.0)], ..Default::default() };
        for s in site::find_sites(land, &query, 6, 18.0, 5) {
            sites.fs(&[s.x, s.y, s.z]);
        }
    }
    let mut walked = Digest::new();
    for water in [false, true] {
        let reach = site::reachable(land, None, [0.0, 0.0], &site::Walk { max_slope: 0.8, water, props: None });
        walked.f(reach.fraction());
        for k in 0..400 {
            let t = k as f32 / 400.0;
            walked.word(reach.contains(x0 + (x1 - x0) * t, z0 + (z1 - z0) * (t * 7.0).fract()) as u64);
        }
    }
    let mut offers = Digest::new();
    let field = ecology::Field::new(land, None);
    for k in 0..500 {
        let (x, z) = (rng.range(x0, x1), rng.range(z0, z1));
        let s = field.site(land, [0.48, 0.64, 0.6], x, z);
        offers.fs(&[s.moisture, s.slope, s.sun, s.shore, s.trees, s.canopy, s.height, s.normal[0], s.normal[1], s.normal[2]]);
        let s = field.sample_site(land, k % land.frame().nx, k % land.frame().nz);
        offers.fs(&[s.moisture, s.slope, s.sun, s.shore, s.trees, s.canopy, s.height, s.normal[0], s.normal[1], s.normal[2]]);
    }
    vec![("land", land.fingerprint()), ("asked", at.0), ("footing", footing.0), ("sites", sites.0), ("walked", walked.0), ("offers", offers.0)]
}

fn numbers() {
    let mut rng = integra_math::random::Rng::seeded(3);
    let mut d = [(); 8].map(|_| Digest::new());
    for _ in 0..200_000 {
        let (a, b) = (rng.range(-40.0, 40.0), rng.range(-40.0, 40.0));
        let (s, c) = num::sin_cos_turns(a);
        d[0].fs(&[s, c]);
        d[1].f(num::turns(a, b));
        let w = rng.next_u64();
        d[2].word(num::hash2(w as u32, (w >> 32) as i32, w as i32) as u64);
        d[3].word(num::order_key(f32::from_bits(w as u32)) as u64);
        d[4].word(num::derive(w, w >> 7));
        d[5].f(num::fade(a));
    }
    for (kind, seed) in [(noise::NoiseKind::Fbm, 1), (noise::NoiseKind::Ridged, 2), (noise::NoiseKind::Billow, 3)] {
        for octaves in [1, 4, 12] {
            let f = noise::Fractal::new(seed, kind, noise::Octaves { count: octaves, lacunarity: 2.03, gain: 0.47 });
            for span in [3.0, 900.0, 5e6] {
                let mut xs: Vec<f32> = (0..1003).map(|_| rng.range(-span, span)).collect();
                let mut ys: Vec<f32> = (0..1003).map(|_| rng.range(-span, span)).collect();
                xs[5] = -0.0;
                ys[5] = 0.0;
                xs[9] = 3.0;
                ys[9] = -7.0;
                let mut out = vec![0.0; 1003];
                f.sample_many(&mut xs, &mut ys, &mut out);
                d[6].fs(&out);
            }
        }
    }
    let warp = noise::Warp::new(77, 3, 40.0, 12.0);
    let mut xs: Vec<f32> = (0..1003).map(|_| rng.range(-300.0, 300.0)).collect();
    let mut ys: Vec<f32> = (0..1003).map(|_| rng.range(-300.0, 300.0)).collect();
    warp.apply_many(&mut xs, &mut ys);
    d[7].fs(&xs);
    d[7].fs(&ys);
    for (name, d) in ["sin_cos_turns", "turns", "hash2", "order_key", "derive", "fade", "sample_many", "warp"].iter().zip(d) {
        println!("numbers 0 {name} {:016x}", d.0);
    }
    println!("numbers 0 poured {:016x}", looks::poured());
}

fn main() {
    let time = std::env::args().any(|a| a == "--time");
    let only = std::env::args().nth(2);
    if !time {
        numbers();
    }
    for (name, recipe, seed) in cases() {
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        if time {
            // The fastest of five runs, stage by stage.
            let mut best: Vec<(String, f64)> = Vec::new();
            for _ in 0..5 {
                let (mut at, mut k) = (Instant::now(), 0);
                generate(&recipe, seed, &mut |stage, _| {
                    let ms = at.elapsed().as_secs_f64() * 1e3;
                    if best.len() == k {
                        best.push((stage.to_string(), ms));
                    }
                    best[k].1 = best[k].1.min(ms);
                    (at, k) = (Instant::now(), k + 1);
                });
            }
            let total: f64 = best.iter().map(|b| b.1).sum();
            let stages: Vec<String> = best.iter().map(|(s, ms)| format!("{s} {ms:.1}")).collect();
            println!("{name} {seed}: {total:.1} ms: {}", stages.join(", "));
            if recipe.size[0] <= 400.0 {
                for (what, ms) in looks::time(&Land::shape(&recipe, seed)) {
                    println!("  {what} {ms:.3}");
                }
            }
            continue;
        }
        println!("{name} {seed} recipe {:016x}", recipe.fingerprint());
        generate(&recipe, seed, &mut |stage, hash| println!("{name} {seed} {stage} {:016x}", hash()));
        if recipe.size[0] <= 400.0 {
            let land = Land::shape(&recipe, seed);
            for (what, hash) in questions(&land).into_iter().chain(looks::looks(&land)) {
                println!("{name} {seed} {what} {hash:016x}");
            }
        }
    }
    for (name, b) in looks::backdrops() {
        if time || only.is_some() {
            continue;
        }
        for (what, hash) in looks::of_backdrop(&b) {
            println!("backdrop/{name} {} {what} {hash:016x}", b.seed);
        }
    }
}
