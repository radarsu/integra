//! Time Base::new after shaping the biome and resolving the level's authored matter.
use integra_kernel::serde_json::{Value, from_str};
use integra_math::hash::Fnv64;
use integra_matter::{Base, Config, Shape};
use integra_terrain::{Land, Recipe, patch};
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

pub fn measure(data: &Path, level: &str) {
    let read = |file| fs::read_to_string(data.join(file)).unwrap();
    let level: Value = from_str(&fs::read_to_string(data.join(format!("levels/{level}.json"))).unwrap()).unwrap();
    let terrain = &level["terrain"];
    let biome = data.join(format!("terrain/{}.json", terrain["biome"].as_str().unwrap()));
    let recipe = Recipe::patched(&fs::read_to_string(biome).unwrap(), &terrain["patch"]).unwrap();
    let land = Land::shape(&recipe, terrain["map_seed"].as_u64().unwrap());
    let mut matter = from_str(&read("terrain/matter/default.json")).unwrap();
    patch(&mut matter, &terrain["matter"]);
    let zones: Vec<_> = recipe.zones.rules.iter().map(|zone| zone.name.as_str()).collect();
    let config = Config::parse(&matter, &zones).unwrap();
    let mut capsules = config.clone();
    capsules.stamps.retain(|stamp| matches!(stamp.shape, Shape::Capsule { .. }));

    println!("stamps,median_ms,mad,bricks,digest");
    for (name, config) in [("all", config), ("capsules", capsules)] {
        let bake = || Base::new(config.clone(), &land);
        let base = bake();
        let mut digest = Fnv64::default();
        let mut count = 0;
        for [bx, bz] in base.stamped_columns() {
            for (by, bytes) in base.stamped(bx, bz) {
                for axis in [bx, *by, bz] {
                    digest.write(&axis.to_le_bytes());
                }
                digest.write(bytes);
                count += 1;
            }
        }
        let mut samples = [0.0; 11];
        for sample in &mut samples {
            let start = Instant::now();
            let base = black_box(bake());
            *sample = start.elapsed().as_secs_f64() * 1000.0;
            drop(base);
        }
        let med = super::median(samples);
        let mad = super::median(samples.map(|t| (t - med).abs()));
        println!("{name},{med:.3},{mad:.3},{count},{:016x}", digest.finish());
    }
}
