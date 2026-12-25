//! Foundation tops stay above the graded ground in generated towns; towns placed by hand stand
//! where and as their recipes say; the measures solids are laid out by.

use serde_json::{Value, json};

use super::*;

pub(crate) fn valley() -> integra_terrain::Recipe {
    integra_terrain::Recipe::from_value(json!({
        "name": "test valley",
        "size": [192, 192],
        "shape": {
            "base": 3,
            "layers": [
                { "name": "floor", "scale": 70, "amplitude": 3, "octaves": 4 },
                { "name": "ridges", "noise": "ridged", "scale": 60, "amplitude": 22,
                  "mask": { "scale": 90, "from": 0.2, "to": 0.9, "edge": 1.0 } }
            ],
            "edges": { "width": 45, "height": 16 },
            "basins": { "count": [1, 1], "radius": [12, 12], "depth": [3, 3], "max_height": 8, "edge_margin": 50 }
        },
        "erosion": { "hydraulic": { "droplets": { "per_sample": 0.3 } }, "talus": 1.0, "talus_passes": 4 },
        "water": { "min_area": 40, "min_depth": 0.5, "max_fraction": 0.1 },
        "zones": {
            "rules": [
                { "name": "lake", "water": true, "colors": ["#305070"] },
                { "name": "rock", "slope": [0.9, 100], "colors": ["#707070"] },
                { "name": "forest", "moisture": [0.55, 1], "colors": ["#205020"] },
                { "name": "meadow", "colors": ["#60a040"] },
                { "name": "road", "painted": true, "colors": ["#a08860"] },
                { "name": "plaza", "painted": true, "colors": ["#b0a090"] },
                { "name": "yard", "painted": true, "colors": ["#8a7a5a"] }
            ]
        },
        "scatter": [
            { "name": "tree", "density": { "forest": 0.03, "meadow": 0.004 }, "spacing": 3, "radius": 0.3,
              "height": 6, "solid": true, "max_slope": 0.8, "shore": [2, 1e9] }
        ]
    }))
    .unwrap()
}

pub(crate) fn town_json() -> Value {
    json!({
        "name": "test town",
        "core": { "plaza": 10, "keep": 16 },
        "extent": 90,
        "roads": [
            { "name": "main", "width": 5, "max_grade": 0.15, "grade_cost": 5, "bridge_cost": 6, "deck": "plank", "rail": "timber" },
            { "name": "lane", "width": 3, "max_grade": 0.25, "stairs": 0.9, "bridge_cost": 4, "deck": "plank", "diagonal": 1.1 }
        ],
        "exits": { "count": 2, "road": "main", "separation": 80 },
        "growth": [ { "road": "lane", "spacing": 26, "reach": [0, 80] } ],
        "loops": { "road": "lane", "reach": 24 },
        "paint": { "road": "road", "plaza": "plaza", "yard": "yard" },
        "districts": [
            { "name": "centre", "distance": [0, 40], "archetypes": { "shop": 1, "house": 1 }, "rise": 0.8, "color": "#d04040" },
            { "name": "homes", "distance": [0, 90], "archetypes": { "house": 3, "flat": 1 }, "fill": 0.8, "color": "#4060d0" }
        ],
        "archetypes": [
            { "name": "house", "width": [10, 12], "depth": [10, 12], "floors": [1, 2], "floor_height": 4.6, "roof": "gable", "pitch": 0.75, "overhang": 1.0, "balcony": 0.5,
              "materials": { "wall": "plaster", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone" } },
            { "name": "flat", "width": [12, 14], "depth": [12, 14], "floors": [2, 3], "floor_height": 4.4, "roof": "flat", "tank": 0.8, "step": 1.0,
              "foundations": ["pad", "terrace", "stilts", "piles"],
              "materials": { "wall": "plaster", "frame": "timber", "roof": "stone", "floor": "plank", "base": "stone", "accent": "tiles" } },
            { "name": "shop", "width": [10, 12], "depth": [11, 13], "floors": [1, 2], "floor_height": 4.6, "roof": "hip", "pitch": 0.6, "purpose": "shop", "awning": 1,
              "materials": { "wall": "plaster", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone", "accent": "tiles" } },
            { "name": "tower", "width": [20, 20], "depth": [26, 26], "floors": [3, 3], "floor_height": 4.4, "purpose": "civic",
              "materials": { "wall": "plaster", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone", "accent": "tiles" } },
            { "name": "temple", "width": [12, 12], "depth": [12, 12], "floors": [3, 3], "floor_height": 4.2, "purpose": "civic",
              "materials": { "wall": "plaster", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone" } }
        ],
        "resources": [
            { "name": "timber", "zones": ["forest"], "edge": 5, "distance": [30, 90], "count": 1, "road": "lane", "radius": 7 }
        ],
        "landmarks": [
            { "name": "tower", "archetype": "tower", "at": "core" },
            { "name": "temple", "archetype": "temple", "at": "hilltop", "distance": [30, 85], "road": "lane" }
        ],
        "materials": {
            "plaster": { "color": "#e6dcc8" },
            "paper": { "color": "#efe6d0", "pattern": "lattice", "scale": 0.3, "emissive": 0.1 },
            "cloth": { "color": "#283a6c" },
            "timber": { "color": "#5a3b25", "pattern": "planks", "scale": 0.2 },
            "plank": { "color": "#8a6a45", "pattern": "planks", "scale": 0.25 },
            "tiles": { "color": "#a8402a" },
            "stone": { "color": "#77736c", "pattern": "masonry" },
            "lamp": { "color": "#ffd890", "emissive": 2 }
        }
    })
}

fn town_recipe() -> Recipe {
    Recipe::from_value(town_json()).unwrap()
}

#[test]
fn foundation_tops_clear_the_graded_ground() {
    let mut checked = [0; 2];
    for (seed, cell) in [(3, 1.0), (4, 2.0), (5, 4.0)] {
        let mut terrain = valley();
        terrain.cell = cell;
        let land = Land::shape(&terrain, seed);
        let Planned { town, land } = Settlement::plan(&land, &town_recipe(), &Blocks, seed, None).unwrap();
        for lot in &town.lots {
            let building = &town.buildings[lot.building as usize];
            let kind = match lot.foundation {
                Foundation::Pad => 0,
                Foundation::Terrace => 1,
                _ => continue,
            };
            let plinths = building.pieces(&town).iter().filter(|p| p.role == Role::Plinth);
            for piece in plinths {
                checked[kind] += 1;
                let b = piece.hull.bounds;
                // Include the edges: a centre-only check misses triangles rising through a
                // foundation's corners. A quarter metre also samples between terrain vertices.
                let nx = ((b.max.x - b.min.x) * 4.0).ceil() as u32;
                let nz = ((b.max.z - b.min.z) * 4.0).ceil() as u32;
                for j in 0..=nz {
                    for i in 0..=nx {
                        let x = b.min.x + (b.max.x - b.min.x) * i as f32 / nx as f32;
                        let z = b.min.z + (b.max.z - b.min.z) * j as f32 / nz as f32;
                        let ground = land.ground.height_at(x, z);
                        assert!(
                            b.max.y - ground >= 0.1,
                            "seed {seed}, cell {cell}, foundation at ({x}, {z}): {b:?}, ground {ground}, lot {lot:?}"
                        );
                        assert!(b.min.y < ground, "the foundation must extend into the ground");
                    }
                }
            }
        }
    }
    assert!(checked.iter().all(|n| *n > 0), "exercise both pads and terraces: {checked:?}");
}

// ---- placed by hand ------------------------------------------------------------------------------

/// A hamlet placed by hand: no exits, growth, districts or resources; a lane laid through three
/// points (over the lake's edge at about x = -30), two houses on the land, a tower on a floor
/// of its own, and two lampposts, one on a floor of its own (what a style builds there: the
/// plain [`Blocks`] furnish nothing, but the spots are checked and their ground held).
fn hamlet_json() -> Value {
    json!({
        "name": "hamlet",
        "core": { "plaza": 5, "keep": 5 },
        "extent": 60,
        "roads": [ { "name": "lane", "width": 3, "max_grade": 0.25, "stairs": 0.9, "bridge_cost": 4, "deck": "plank", "rail": "timber" } ],
        "routes": [ { "name": "the way in", "road": "lane", "through": [[-40, 10], [0, 10], [10, 30]] } ],
        "paint": { "road": "road", "plaza": "plaza", "yard": "yard" },
        "archetypes": [
            { "name": "house", "width": [10, 12], "depth": [10, 12], "floors": [1, 2], "floor_height": 4.6,
              "materials": { "wall": "plaster", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone" } },
            { "name": "tower", "form": "tower", "width": [6, 6], "depth": [6, 6], "floors": [2, 2], "floor_height": 4.4, "purpose": "none",
              "materials": { "wall": "stone", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone" } }
        ],
        "landmarks": [
            { "name": "homes", "archetype": "house", "at": "spot",
              "spots": [ { "at": [-20, 22], "facing": 2 }, { "at": [22, -20], "facing": 1, "size": [10, 10] } ] },
            { "name": "lookout", "archetype": "tower", "at": "spot", "spots": [ { "at": [26, 26], "facing": 3, "floor": 9.0 } ] }
        ],
        "furnish": [
            { "name": "lamps", "item": "lamppost", "material": "timber", "accent": "lamp",
              "spots": [ { "at": [-5, 12.5], "facing": 1 }, { "at": [5, 7.5], "facing": 3, "floor": 9.0 } ] }
        ],
        "materials": {
            "plaster": { "color": "#e6dcc8" },
            "timber": { "color": "#5a3b25", "pattern": "planks", "scale": 0.2 },
            "plank": { "color": "#8a6a45", "pattern": "planks", "scale": 0.25 },
            "tiles": { "color": "#a8402a" },
            "stone": { "color": "#77736c", "pattern": "masonry" },
            "lamp": { "color": "#ffd890", "emissive": 2 }
        }
    })
}

fn hamlet() -> (Recipe, Planned) {
    let recipe = Recipe::from_value(hamlet_json()).unwrap();
    let land = Land::shape(&valley(), 4);
    let planned = Settlement::plan(&land, &recipe, &Blocks, 4, Some([0.0, 0.0])).unwrap();
    (recipe, planned)
}

/// The buildings of an archetype, by name.
fn of<'t>(town: &'t Settlement, archetype: &str) -> Vec<&'t Building> {
    let a = town.recipe.archetype(archetype).unwrap() as u16;
    town.buildings.iter().filter(|b| b.what == What::Archetype(a)).collect()
}

#[test]
fn a_hamlet_stands_where_it_is_placed() {
    let (recipe, Planned { town, .. }) = hamlet();
    let (_, again) = hamlet();
    assert_eq!(town.fingerprint(), again.town.fingerprint(), "planned twice, the same hamlet");
    assert!(town.exits.is_empty() && town.resources.is_empty());

    // Every landmark's building where its spot says, facing its way: one lot each.
    let mut placed = 0;
    for l in &recipe.landmarks {
        let built = of(&town, &l.archetype);
        assert_eq!(built.len(), l.spots.len(), "`{}`", l.name);
        for (b, spot) in built.iter().zip(&l.spots) {
            assert!(
                (b.origin[0] - spot.at[0]).abs() < 1e-3 && (b.origin[2] - spot.at[1]).abs() < 1e-3,
                "`{}` at {:?}",
                l.name,
                b.origin
            );
            assert_eq!(b.facing, spot.facing);
            if let Some(floor) = spot.floor {
                assert!(b.origin[1] - floor >= 0.1, "`{}` a step above its floor: {}", l.name, b.origin[1]);
            }
            // Every piece rests only on pieces of its building that come before it.
            for (k, piece) in b.pieces(&town).iter().enumerate() {
                assert!(
                    piece.rests_on.iter().all(|&r| (r as usize) < k),
                    "piece {k} rests on a later one: {:?}",
                    piece.rests_on
                );
            }
            placed += 1;
        }
    }
    assert_eq!(placed, 3);
    assert_eq!(town.lots.len(), 3);
    // The house given a size has it.
    let house = of(&town, "house")[1];
    let lot = &town.lots[house.lot as usize];
    let [x0, z0, x1, z1] = lot.footprint;
    assert!((x1 - x0 - 10.0).abs() < 1e-3 && (z1 - z0 - 10.0).abs() < 1e-3, "{:?}", lot.footprint);
    // On its own floor nothing is fitted: its plinth from the lowest land under it up to a step
    // above that floor, never flush with it (coplanar faces z-fight).
    let tower = of(&town, "tower")[0];
    let lot = &town.lots[tower.lot as usize];
    assert!(lot.floor - 9.0 >= 0.1 && lot.floor == tower.origin[1], "{lot:?}");
    let plinth = &tower.pieces(&town)[0];
    assert_eq!(plinth.role, Role::Plinth);
    assert!(plinth.hull.bounds.min.y < lot.base && plinth.hull.bounds.max.y == lot.floor, "{:?}", plinth.hull.bounds);
    // The plain style furnishes nothing, even where spots say.
    assert!(town.buildings.iter().all(|b| !matches!(b.what, What::Item(_))));

    // The route: one road of its kind from its first point to its last, by its middle one,
    // bridged where it crosses the lake.
    assert_eq!(town.roads.len(), 1);
    let road = &town.roads[0];
    let (first, last) = (road.points[0], road.points[road.points.len() - 1]);
    assert!((first[0] + 40.0).abs() < 1e-3 && (first[2] - 10.0).abs() < 1e-3, "{first:?}");
    assert!((last[0] - 10.0).abs() < 1e-3 && (last[2] - 30.0).abs() < 1e-3, "{last:?}");
    let by =
        road.points.iter().map(|p| ((p[0] * p[0]) + (p[2] - 10.0) * (p[2] - 10.0)).sqrt()).fold(f32::MAX, f32::min);
    assert!(by < 1.0, "the road passes its middle point: {by} m off");
    assert!(road.ways.contains(&Way::Bridge), "it bridges the lake's edge");
    assert!(town.buildings.iter().any(|b| b.what == What::Bridge(0)), "its bridge is built");
}

/// What is set down loose stands on the lowest of the ground under it, and leaves that ground as it was:
/// a cart on a slope, where a house would have its floor cut.
#[test]
fn what_is_loose_leaves_the_ground_as_it_lies() {
    let at = [26.0, 26.0];
    let planned = |loose: bool| {
        let mut json = hamlet_json();
        json["landmarks"][1]["spots"] = json!([{ "at": at, "facing": 3, "loose": loose }]);
        let recipe = Recipe::from_value(json).unwrap();
        Settlement::plan(&Land::shape(&valley(), 4), &recipe, &Blocks, 4, None).unwrap()
    };
    let (loose, fitted) = (planned(true), planned(false));
    let before = Land::shape(&valley(), 4);
    let under = |land: &Land| -> Vec<f32> {
        (0..49).map(|k| land.ground.height_at(at[0] - 3.0 + (k % 7) as f32, at[1] - 3.0 + (k / 7) as f32)).collect()
    };
    let (was, is) = (under(&before), under(&loose.land));
    assert_eq!(was, is, "its ground is as it was");
    assert_ne!(was, under(&fitted.land), "where a building's is fitted to it");
    let low = was.iter().copied().fold(f32::MAX, f32::min);
    let floor = of(&loose.town, "tower")[0].origin[1];
    assert!((floor - low).abs() < 0.1, "it stands at {floor}, over ground no lower than {low}");
}

#[test]
fn placing_by_hand_is_checked() {
    let fails = |patch: Value, why: &str| {
        let mut recipe = hamlet_json();
        integra_terrain::patch(&mut recipe, &patch);
        let err = Recipe::from_value(recipe).expect_err(why);
        assert!(err.contains(why), "{err}");
    };
    fails(json!({ "landmarks": [ { "name": "lookout", "at": "core" } ] }), "needs `spots` exactly when");
    fails(json!({ "landmarks": [ { "name": "lookout", "spots": [] } ] }), "needs `spots` exactly when");
    fails(
        json!({ "landmarks": [ { "name": "lookout", "spots": [ { "at": [26, 26], "facing": 4 } ] } ] }),
        "facing must be 0..3",
    );
    fails(
        json!({ "landmarks": [ { "name": "lookout", "spots": [ { "at": [26, 26], "size": [0, 3] } ] } ] }),
        "size must be positive",
    );
    fails(
        json!({ "landmarks": [ { "name": "lookout", "spots": [ { "at": [26, 26], "loose": true, "floor": 9.0 } ] } ] }),
        "is `loose` on the ground, and has a `floor`",
    );
    fails(json!({ "routes": [ { "name": "the way in", "through": [[0, 0]] } ] }), "at least two points");
    fails(json!({ "routes": [ { "name": "the way in", "road": "main" } ] }), "names road kind `main`");
    fails(
        json!({ "furnish": [ { "name": "lamps", "spots": [ { "at": [0, 0], "facing": 9 } ] } ] }),
        "facing must be 0..3",
    );
    fails(
        json!({ "furnish": [ { "name": "lamps", "spots": [ { "at": [0, 0], "size": [1, 1] } ] } ] }),
        "a furnishing is its item's size",
    );
    // On the land only.
    let mut recipe = hamlet_json();
    integra_terrain::patch(
        &mut recipe,
        &json!({ "routes": [ { "name": "the way in", "through": [[0, 0], [150, 0]] } ] }),
    );
    let recipe = Recipe::from_value(recipe).unwrap();
    let err = Settlement::plan(&Land::shape(&valley(), 4), &recipe, &Blocks, 4, None).map(|_| ()).unwrap_err();
    assert!(err.contains("off the land"), "{err}");
}

#[test]
fn a_town_placing_nothing_by_hand_serialises_as_before() {
    // The recipe's fingerprint (and so every town planned before) is unchanged by the fields
    // for placing by hand while they are empty.
    let text = serde_json::to_value(town_recipe()).unwrap();
    assert!(text.get("routes").is_none());
    assert!(text["landmarks"].as_array().unwrap().iter().all(|l| l.get("spots").is_none()));
    assert!(text.get("furnish").is_none_or(|f| f.as_array().unwrap().iter().all(|f| f.get("spots").is_none())));
}

// ---- every way for a reason --------------------------------------------------------------------

/// The test town planned with and without taking up the ways that serve nothing.
fn pruned_and_not(seed: u64) -> (Planned, Planned, Land) {
    let mut json = town_json();
    let whole = Recipe::from_value(json.clone()).unwrap();
    json["prune"] = json!({ "detour": 2.0, "past": 2.0 });
    let pruned = Recipe::from_value(json).unwrap();
    let land = Land::shape(&valley(), seed);
    let a = Settlement::plan(&land, &pruned, &Blocks, seed, None).unwrap();
    let b = Settlement::plan(&land, &whole, &Blocks, seed, None).unwrap();
    (a, b, land)
}

#[test]
fn the_ways_that_serve_nothing_are_taken_up_and_their_land_given_back() {
    let flat = |a: [f32; 3], b: [f32; 3]| ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let mut taken = 0.0f32;
    for seed in [3, 4, 7] {
        let (Planned { town, land }, Planned { town: whole, .. }, original) = pruned_and_not(seed);
        let length = |t: &Settlement| t.roads.iter().map(Road::length).sum::<f32>();
        assert!(length(&town) <= length(&whole) + 1e-3, "seed {seed}: pruning never lays more road");
        taken += length(&whole) - length(&town);
        // The same buildings stand: only ways are taken up.
        assert_eq!(town.lots.len(), whole.lots.len(), "seed {seed}");
        // Every road's end meets another road or comes to what it serves.
        for (r, road) in town.roads.iter().enumerate() {
            for end in [road.points[0], road.points[road.points.len() - 1]] {
                let meets =
                    town.roads.iter().enumerate().any(|(o, other)| {
                        o != r && other.points.iter().any(|q| flat(*q, end) <= other.width * 0.5 + 2.6)
                    });
                let fronted = town.lots.iter().any(|l| {
                    let f = l.footprint;
                    let dx = (f[0] - end[0]).max(end[0] - f[2]).max(0.0);
                    let dz = (f[1] - end[2]).max(end[2] - f[3]).max(0.0);
                    (dx * dx + dz * dz).sqrt() <= road.width + 6.0
                });
                let comes_to = town.resources.iter().any(|s| flat([s.x, 0.0, s.z], end) <= s.radius + 4.1)
                    || town.exits.iter().any(|x| flat(*x, end) <= 4.1)
                    || {
                        // Onto the square plaza, from round its edge.
                        let [x0, z0, x1, z1] = town.plaza.rect();
                        let (dx, dz) =
                            ((x0 - end[0]).max(end[0] - x1).max(0.0), (z0 - end[2]).max(end[2] - z1).max(0.0));
                        (dx * dx + dz * dz).sqrt() <= 4.1
                    };
                assert!(meets || fronted || comes_to, "seed {seed}: road {r} ends at {end:?} serving nothing");
            }
            // A road is what is left of one the town grew: every point of it was a point of one.
            assert!(
                road.points.iter().all(|q| whole.roads.iter().any(|w| w.kind == road.kind && w.points.contains(q))),
                "seed {seed}: road {r} is part of a road grown"
            );
        }
        // The ground a road taken up had graded and painted is the land's again, where no kept
        // road, building or yard reaches.
        let road_zone = land.recipe.zone("road").unwrap() as u8;
        let frame = land.frame();
        let near_kept = |x: f32, z: f32, by: f32| {
            town.roads.iter().any(|r| r.points.iter().any(|q| flat(*q, [x, 0.0, z]) <= r.width * 0.5 + by))
        };
        let (mut gone, mut back) = (0usize, 0usize);
        for w in &whole.roads {
            for q in &w.points {
                let (i, j) = frame.nearest(q[0], q[2]);
                let [x, z] = frame.position(i, j);
                if near_kept(x, z, 2.5 + 1.0) || town.built.get(i, j) || land.hydrology.lake.get(i, j) != 0 {
                    continue;
                }
                gone += 1;
                assert_ne!(land.zones.get(i, j), road_zone, "seed {seed}: ({x}, {z}) is painted a road still");
                back += usize::from((land.ground.heights.get(i, j) - original.ground.heights.get(i, j)).abs() < 0.01);
            }
        }
        assert!(
            back as f32 >= gone as f32 * 0.9,
            "seed {seed}: {back} of {gone} samples of the ways taken up are the land's again"
        );
    }
    assert!(taken > 20.0, "some way served nothing in the test towns ({taken} m taken up)");
}

/// What is asked of a town nothing is built in yet is answered: no doorway is anywhere.
#[test]
fn nothing_stands_in_a_doorway_before_the_first_building() {
    let (recipe, land) = (town_recipe(), Land::shape(&valley(), 1));
    let p = crate::planner::Planner::new(&land, &recipe, &Blocks, 1);
    let everywhere = Aabb { min: Vec3::new(-1e3, -1e3, -1e3), max: Vec3::new(1e3, 1e3, 1e3) };
    assert!(!p.in_doorway(&everywhere, u32::MAX));
}

// ---- set dressing --------------------------------------------------------------------------------

/// Furnishings cleared away are not drawn, so they fight nothing either.
#[test]
fn what_is_cleared_away_fights_nothing() {
    let (town, _) = dressed_town();
    let cushion = |furnishing| crate::Decor {
        shape: crate::Shape::Box { min: [0.0, 0.0, 0.0], max: [1.0, 0.1, 1.0] },
        material: 0,
        piece: crate::Decor::ALWAYS,
        soft: true,
        furnishing,
        cleared: false,
    };
    let mut dressed =
        crate::Dressed { decor: vec![cushion(false), cushion(true)], buildings: vec![(0, 0..2)], ..Default::default() };
    let fights = |dressed: &crate::Dressed| crate::draw::fights(&town, dressed, &|_| false).len();
    assert_eq!(fights(&dressed), 6, "a box in another of its size fights it on every side");
    dressed.clear_furnishings(0);
    assert_eq!(fights(&dressed), 0);
}

/// The test town with set-dressing rules in every context a ground thing stands in, and growth.
fn dressed_town() -> (Settlement, Land) {
    let mut json = town_json();
    json["dressing"] = json!({
        "clear": { "door": 1.8, "road": 0.3 },
        "rules": [
            { "name": "foot", "at": "wall-base", "layer": "permanent", "kits": { "a/foot": 1 }, "every": 2, "out": 0.3, "gap": 0.4 },
            { "name": "door", "at": "doorway", "layer": "permanent", "kits": { "a/door": 1 }, "out": 0.3 },
            { "name": "street", "at": "street", "layer": "state", "kits": { "a/street": 1, "a/other": 2 }, "every": 3, "out": 0.5, "gap": 0.8 },
            { "name": "edge", "at": "lot-edge", "layer": "permanent", "kits": { "a/edge": 1 }, "every": 2, "out": 0.5, "chance": 0.7 },
            { "name": "yard", "at": "yard", "layer": "state", "kits": { "a/yard": 1 }, "every": 3, "gap": 1.0 },
            { "name": "corner", "at": "corner", "layer": "story", "cluster": [ { "kit": "a/one" }, { "kit": "a/two", "at": [0.8, 0, 0] } ], "out": 0.5 },
            { "name": "plaza", "at": "plaza", "layer": "permanent", "kits": { "a/plaza": 1 }, "every": 5 },
            { "name": "ivy", "at": "wall", "layer": "permanent", "chance": 0.5,
              "growth": { "kind": "ivy", "leaf": "plaster", "stem": "timber", "cover": 0.5, "height": [1, 3], "width": [1, 2], "density": 60, "size": [0.06, 0.1] } },
            { "name": "smoke", "at": "ridge", "layer": "state", "every": 3, "most": 1, "kits": { "a/chimney": 1 }, "emit": [ { "effect": "chimney-smoke", "at": [0, 1.2, 0] } ] },
            { "name": "dirt", "at": "wall", "layer": "permanent", "mark": { "kind": "dirt", "height": 0.5, "color": "#3a2e22", "opacity": 0.5 } }
        ]
    });
    let recipe = Recipe::from_value(json).expect("the rules parse");
    let land = Land::shape(&valley(), 3);
    let Planned { town, land } = Settlement::plan(&land, &recipe, &Blocks, 3, None).unwrap();
    (town, land)
}

/// What stands alone at a hand-placed spot gives off what its rule says exactly there: on the
/// building's own spot, whatever stands or lies about it, for the archetypes the rule names alone.
#[test]
fn what_stands_alone_gives_off_its_fire_on_its_own_spot() {
    let rules = |rule: Value| {
        let mut json = town_json();
        json["dressing"] = json!({ "rules": [rule] });
        Recipe::from_value(json)
    };
    let fire = json!({ "name": "fire", "at": "stand", "layer": "permanent", "archetypes": ["tower"], "up": 0.4, "emit": [ { "effect": "camp-fire" } ] });
    let mut nobody = fire.clone();
    nobody["archetypes"] = json!([]);
    assert!(rules(nobody).is_err_and(|e| e.contains("keeps to")), "it names what it keeps to");
    let mut unknown = fire.clone();
    unknown["archetypes"] = json!(["lighthouse"]);
    assert!(rules(unknown).is_err_and(|e| e.contains("lighthouse")), "and an archetype there is");

    let recipe = rules(fire).expect("the rule parses");
    let land = Land::shape(&valley(), 3);
    let Planned { town, land } = Settlement::plan(&land, &recipe, &Blocks, 3, None).unwrap();
    let all: Vec<u32> = (0..town.buildings.len() as u32).filter(|&b| town.planned(b)).collect();
    let tower = recipe.archetype("tower").unwrap() as u16;
    let mut spots: Vec<[f32; 3]> = all
        .iter()
        .map(|&b| &town.buildings[b as usize])
        .filter(|b| matches!(b.what, What::Archetype(a) if a == tower))
        .map(|b| [b.origin[0], b.origin[1] + 0.4, b.origin[2]])
        .collect();
    let mut fires: Vec<[f32; 3]> = town.dress(&Blocks, &land, &all).emitters.iter().map(|e| e.at).collect();
    let order = |a: &[f32; 3], b: &[f32; 3]| a[0].total_cmp(&b[0]).then(a[2].total_cmp(&b[2]));
    spots.sort_by(order);
    fires.sort_by(order);
    assert!(!spots.is_empty(), "a tower stands in the town");
    assert_eq!(fires, spots, "one fire a tower, on its own spot");
}

/// What a building gives off comes from something on it: smoke rising from a bare roof is refused
/// (the chimney is what makes it), what drifts in the open air (fireflies over the water) needs
/// nothing; and what stands on a ridge stands on the ridge, never down a hip's slope.
#[test]
fn what_a_building_gives_off_comes_from_something_on_it_and_a_ridge_s_spots_are_on_its_crest() {
    let rules = |rule: Value| {
        let mut json = town_json();
        json["dressing"] = json!({ "rules": [rule] });
        Recipe::from_value(json)
    };
    let bare = rules(
        json!({ "name": "smoke", "at": "ridge", "layer": "state", "every": 3, "emit": [ { "effect": "chimney-smoke" } ] }),
    );
    assert!(bare.as_ref().is_err_and(|e| e.contains("from nothing")), "{:?}", bare.err());
    let lantern =
        json!({ "name": "moths", "at": "eaves", "layer": "permanent", "every": 4, "emit": [ { "effect": "moths" } ] });
    assert!(rules(lantern).is_err(), "moths at the eaves need their lantern");
    let air = json!({ "name": "fireflies", "at": "yard", "layer": "state", "every": 8, "emit": [ { "effect": "fireflies" } ] });
    assert!(rules(air).is_ok(), "the open air gives off fireflies by itself");

    let (town, land) = dressed_town();
    let all: Vec<u32> = (0..town.buildings.len() as u32).filter(|&b| town.planned(b)).collect();
    let dressed = town.dress(&Blocks, &land, &all);
    let chimneys: Vec<&KitUse> = dressed.kits.iter().filter(|k| &*k.kit == "a/chimney").collect();
    assert!(!chimneys.is_empty(), "chimneys on some ridges");
    for k in chimneys {
        let building = town.pieces[k.piece as usize].building;
        let roof = |x: f32, z: f32| {
            town.pieces
                .iter()
                .filter(|p| p.building == building && p.role == Role::Roof)
                .filter_map(|p| p.hull.top_at(x, z))
                .reduce(f32::max)
        };
        let [x, y, z] = k.place.at;
        assert!(
            roof(x, z).is_some_and(|top| (top - y).abs() < 0.05),
            "building {building}: on its roof at {:?}",
            k.place.at
        );
        for (dx, dz) in [(0.3, 0.0), (-0.3, 0.0), (0.0, 0.3), (0.0, -0.3)] {
            let around = roof(x + dx, z + dz);
            assert!(
                around.is_none_or(|h| h <= y + 0.06),
                "building {building}: the roof rises past its ridge spot {:?}",
                k.place.at
            );
        }
    }
}

#[test]
fn set_dressing_is_the_same_wherever_it_is_dressed_and_keeps_off_the_ways() {
    let (town, land) = dressed_town();
    let all: Vec<u32> = (0..town.buildings.len() as u32).filter(|&b| town.planned(b)).collect();
    let whole = town.dress(&Blocks, &land, &all);
    assert!(whole.kits.iter().all(|k| k.soft), "set dressing is soft");
    let kinds: std::collections::BTreeSet<&str> = whole.kits.iter().map(|k| &*k.kit).collect();
    for kit in ["a/foot", "a/edge", "a/one", "a/two"] {
        assert!(kinds.contains(kit), "no {kit} placed: {kinds:?}");
    }
    assert!(!whole.marks.is_empty() && !whole.emitters.is_empty() && !whole.props.is_empty());
    assert!(!whole.details.is_empty() && whole.details.iter().all(|d| d.soft), "ivy grows, soft");
    // Building by building, in any order, a building is dressed the same.
    let mut back: Vec<u32> = all.clone();
    back.reverse();
    let reversed = town.dress(&Blocks, &land, &back);
    for (k, &(b, _)) in whole.buildings.iter().enumerate() {
        let j = reversed.buildings.iter().position(|(o, _)| *o == b).unwrap();
        assert_eq!(whole.kits_of(k), reversed.kits_of(j), "building {b}");
        let alone = town.dress(&Blocks, &land, &[b]);
        assert_eq!(whole.kits_of(k), alone.kits_of(0), "building {b} alone");
    }
    // Nothing on the ground stands on a road or in front of a doorway.
    let ground = |r: u16| {
        let rule = &town.recipe.dressing.rules[r as usize];
        !matches!(
            rule.at,
            dressing::At::Wall | dressing::At::Eaves | dressing::At::Ridge | dressing::At::Roof | dressing::At::Sill
        )
    };
    for p in whole.props.iter().filter(|p| ground(p.rule)) {
        for road in &town.roads {
            for w in road.points.windows(2) {
                let d = {
                    let (a, c) = ([w[0][0], w[0][2]], [w[1][0], w[1][2]]);
                    let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
                    let t = (((p.at[0] - a[0]) * dx + (p.at[2] - a[1]) * dz) / (dx * dx + dz * dz).max(1e-6))
                        .clamp(0.0, 1.0);
                    ((a[0] + dx * t - p.at[0]).powi(2) + (a[1] + dz * t - p.at[2]).powi(2)).sqrt()
                };
                assert!(d >= road.width * 0.5 + 0.3 - 1e-3, "{:?} on a road", p);
            }
        }
        let rule = &town.recipe.dressing.rules[p.rule as usize];
        if rule.at != dressing::At::Doorway {
            for door in &town.doors {
                let c = door.opening.center();
                let ahead = c + door.out * 1.0;
                let (dx, dz) = (p.at[0] - ahead.x, p.at[2] - ahead.z);
                let size = door.opening.max - door.opening.min;
                let half = (size.x * door.out.z.abs() + size.z * door.out.x.abs()) * 0.5;
                assert!(
                    !(dx.abs() < half * door.out.z.abs() + 0.5 * door.out.x.abs()
                        && dz.abs() < half * door.out.x.abs() + 0.5 * door.out.z.abs()),
                    "{p:?} before a door"
                );
            }
        }
    }
}

#[test]
fn growth_faces_out_of_what_it_grows_on() {
    let (town, land) = dressed_town();
    let all: Vec<u32> = (0..town.buildings.len() as u32).filter(|&b| town.planned(b)).collect();
    let dressed = town.dress(&Blocks, &land, &all);
    for d in &dressed.details {
        for mesh in &d.lods.0 {
            let mut facing = 0;
            for t in mesh.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| mesh.vertices[t[k] as usize].position);
                let n = mesh.vertices[t[0] as usize].normal;
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                facing += usize::from(cross[0] * n[0] + cross[1] * n[1] + cross[2] * n[2] > 0.0);
            }
            assert!(
                facing * 10 >= mesh.triangles() * 9,
                "{facing} of {} triangles face their normals",
                mesh.triangles()
            );
        }
    }
}

// ---- layout tools --------------------------------------------------------------------------------

/// The test town with its districts in a row and in courtyard blocks, enclosed, its roads paved
/// and bent, its landmark's views kept and its wealth tiered.
fn composed() -> Recipe {
    let patch = json!({
        "roads": [ { "name": "main", "paving": { "kind": "flagstones", "material": "stone" } } ],
        "districts": [
            { "name": "centre", "frontage": "row", "gap": [0.3, 0.5],
              "enclosure": { "kind": "wall", "height": 1.8, "material": "stone" }, "yard": 2 },
            { "name": "homes", "frontage": "courtyard", "setback": [12, 13],
              "enclosure": { "kind": "fence", "height": 1.2, "thickness": 0.25, "material": "timber" }, "yard": 3 }
        ],
        "composition": {
            "wealth": [30, 60],
            "views": { "width": 6, "plaza": 8, "every": 12, "reach": 90, "clear": 12 },
            "bends": { "roads": ["main", "lane"], "run": 30, "offset": 3 },
            "direct_exits": true
        }
    });
    Recipe::patched(&town_json().to_string(), &patch).unwrap()
}

#[test]
fn a_composed_town_stands_in_rows_courts_and_walls_and_plans_the_same_twice() {
    let recipe = composed();
    let mut enclosed = [0usize; 2];
    for seed in [3u64, 4] {
        let land = Land::shape(&valley(), seed);
        let Planned { town, .. } = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        let again = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        assert_eq!(town.fingerprint(), again.town.fingerprint(), "seed {seed}: planned the same twice");
        for (i, a) in town.lots.iter().enumerate() {
            assert!(a.wealth <= 2, "seed {seed}: a lot's wealth is one of three tiers: {a:?}");
            for b in &town.lots[i + 1..] {
                let [x0, z0, x1, z1] = a.footprint;
                let [u0, v0, u1, v1] = b.footprint;
                let apart = x1 <= u0 + 0.05 || u1 <= x0 + 0.05 || z1 <= v0 + 0.05 || v1 <= z0 + 0.05;
                assert!(apart || a.road == u32::MAX || b.road == u32::MAX, "seed {seed}: lots overlap: {a:?} {b:?}");
            }
        }
        // Runs of wall or fence along open frontage; party walls and courts' fronts in lots.
        enclosed[0] += town.buildings.iter().filter(|b| matches!(b.what, What::Enclosure(_))).count();
        enclosed[1] += town
            .buildings
            .iter()
            .filter(|b| matches!(b.what, What::Archetype(_)))
            .flat_map(|b| b.pieces(&town))
            .filter(|p| p.role == Role::Enclosure)
            .count();
        for p in town.pieces.iter().filter(|p| p.role == Role::Enclosure) {
            assert!(p.hull.bounds.max.y > p.hull.bounds.min.y + 1.0, "seed {seed}: a barrier stands: {p:?}");
        }
    }
    assert!(enclosed.iter().all(|n| *n > 0), "runs and lots' own walls are built: {enclosed:?}");
}

/// The test town whose houses keep a garden behind them and may be raised a storey, its centre
/// in rows.
fn growing() -> Recipe {
    let patch = json!({
        "districts": [ { "name": "centre", "frontage": "row", "gap": [0.3, 0.5], "rows": 2 }, { "name": "homes", "rows": 2 } ],
        "archetypes": [
            { "name": "house", "raise": { "floors": 1, "height": 3.6 },
              "garden": { "depth": 6, "sizes": [0.34, 0.67, 1.0],
                          "edge": { "kind": "fence", "height": 1.2, "thickness": 0.25, "material": "timber" } } }
        ]
    });
    Recipe::patched(&town_json().to_string(), &patch).unwrap()
}

#[test]
fn a_house_keeps_its_garden_and_its_later_forms_stand_apart() {
    let recipe = growing();
    let house = recipe.archetype("house").unwrap();
    let mut gardens = 0;
    for seed in [3u64, 4] {
        let land = Land::shape(&valley(), seed);
        let Planned { town, .. } = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        let again = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        assert_eq!(town.fingerprint(), again.town.fingerprint(), "seed {seed}: planned the same twice");
        // Every planned house has its garden behind it, on no other lot or garden, and every held
        // form is listed once, of a planned building.
        for (i, lot) in town.lots.iter().enumerate() {
            let b = &town.buildings[lot.building as usize];
            assert!(b.held.is_none(), "seed {seed}: a lot's building is planned");
            if b.what != What::Archetype(house as u16) {
                assert!(lot.garden.is_none(), "seed {seed}: only a house keeps a garden");
                continue;
            }
            let g = lot.garden.expect("a house keeps its garden");
            gardens += 1;
            let fp = lot.footprint;
            let behind = match lot.facing {
                0 => g[3] == fp[1],
                1 => g[2] == fp[0],
                2 => g[1] == fp[3],
                _ => g[0] == fp[2],
            };
            assert!(behind, "seed {seed}: its garden lies behind it: {lot:?}");
            for (k, other) in town.lots.iter().enumerate().filter(|(k, _)| *k != i) {
                assert!(
                    !forms::rects_overlap(other.footprint, g, 0.06),
                    "seed {seed}: a garden on lot {k}: {lot:?} {other:?}"
                );
                if let Some(h) = other.garden {
                    assert!(!forms::rects_overlap(h, g, 0.06), "seed {seed}: two gardens overlap: {lot:?} {other:?}");
                }
            }
            let forms: Vec<(Form, u32)> = town.forms_of(lot.building).collect();
            assert_eq!(
                forms.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
                vec![Form::Raised, Form::Garden(0), Form::Garden(1), Form::Garden(2)],
                "seed {seed}: its raised form and its garden at each size"
            );
            let raised = &town.buildings[town.form_of(lot.building, Form::Raised).unwrap() as usize];
            assert_eq!(raised.floors, b.floors + 1, "seed {seed}: raised a storey");
            assert_eq!((raised.origin, raised.facing), (b.origin, b.facing), "seed {seed}: on its own plot");
            assert_ne!(raised.stable, b.stable, "seed {seed}: a key of its own");
            let rooms = |b: u32| town.buildings[b as usize].storeys(&town).len();
            let stairs = |b: u32| town.buildings[b as usize].stairs(&town).len();
            let r = town.form_of(lot.building, Form::Raised).unwrap();
            assert_eq!(
                (rooms(r), stairs(r)),
                (rooms(lot.building) + 1, stairs(lot.building) + 1),
                "seed {seed}: a room more, and a stair up to it"
            );
            let mut last = 0.0f32;
            for k in 0..3u8 {
                let gb = &town.buildings[town.form_of(lot.building, Form::Garden(k)).unwrap() as usize];
                assert_eq!(gb.held, Some(Held { of: lot.building, form: Form::Garden(k) }));
                assert!(
                    gb.pieces.end > gb.pieces.start,
                    "seed {seed}: a garden stands on something or is closed by something"
                );
                let [x0, z0, x1, z1] = [gb.bounds.min.x, gb.bounds.min.z, gb.bounds.max.x, gb.bounds.max.z];
                assert!(
                    x0 >= g[0] - 0.3 && z0 >= g[1] - 0.3 && x1 <= g[2] + 0.3 && z1 <= g[3] + 0.3,
                    "seed {seed}: within its ground"
                );
                let area = (x1 - x0) * (z1 - z0);
                assert!(area > last, "seed {seed}: each size larger than the last");
                last = area;
            }
        }
        // What the town plans never stands on a held form: nothing of it is built where a garden is
        // kept but the house's own forms.
        for lot in town.lots.iter().filter(|l| l.garden.is_some()) {
            let [x0, z0, x1, z1] = lot.garden.unwrap();
            let inside =
                Aabb { min: Vec3::new(x0 + 0.3, f32::MIN, z0 + 0.3), max: Vec3::new(x1 - 0.3, f32::MAX, z1 - 0.3) };
            for p in town.pieces_in(&inside, 0.0) {
                let piece = &town.pieces[p as usize];
                let of = town.buildings[piece.building as usize].held.map_or(piece.building, |h| h.of);
                let low = piece.hull.bounds.min.y < lot.floor + 2.0;
                assert!(
                    of == lot.building || !low,
                    "seed {seed}: building {} stands in a garden: {piece:?}",
                    piece.building
                );
            }
        }
    }
    assert!(gardens > 4, "houses keep gardens: {gardens}");
}

/// A town whose houses keep a front yard as well as a garden.
fn fronted() -> Recipe {
    let mut recipe = growing();
    let house = recipe.archetype("house").unwrap();
    recipe.archetypes[house].front = Some(crate::recipe::Front { note: None, depth: 2.5 });
    recipe
}

#[test]
fn a_house_keeps_its_front_yard_and_its_door_is_walked_to_across_it() {
    let recipe = fronted();
    let house = recipe.archetype("house").unwrap();
    let mut yards = 0;
    for seed in [3u64, 4] {
        let land = Land::shape(&valley(), seed);
        let Planned { town, land } = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        let again = Settlement::plan(&Land::shape(&valley(), seed), &recipe, &Blocks, seed, None).unwrap();
        assert_eq!(town.fingerprint(), again.town.fingerprint(), "seed {seed}: planned the same twice");
        for (i, lot) in town.lots.iter().enumerate() {
            let b = &town.buildings[lot.building as usize];
            if b.what != What::Archetype(house as u16) {
                assert!(lot.front.is_none(), "seed {seed}: only a house keeps a front yard");
                continue;
            }
            let f = lot.front.expect("a house keeps its front yard");
            yards += 1;
            let fp = lot.footprint;
            let before = match lot.facing {
                0 => f[1] == fp[3],
                1 => f[0] == fp[2],
                2 => f[3] == fp[1],
                _ => f[2] == fp[0],
            };
            assert!(before, "seed {seed}: its front yard lies before its door: {lot:?}");
            for (k, other) in town.lots.iter().enumerate().filter(|(k, _)| *k != i) {
                for r in [Some(other.footprint), other.garden, other.front].into_iter().flatten() {
                    assert!(
                        !forms::rects_overlap(r, f, 0.06),
                        "seed {seed}: a front yard on lot {k}'s ground: {lot:?} {other:?}"
                    );
                }
            }
            // Nothing else built stands in it to a body's height.
            let inside = Aabb {
                min: Vec3::new(f[0] + 0.3, lot.floor - 0.1, f[1] + 0.3),
                max: Vec3::new(f[2] - 0.3, lot.floor + 1.8, f[3] - 0.3),
            };
            for q in town.pieces_in(&inside, 0.0) {
                let piece = &town.pieces[q as usize];
                let of = town.buildings[piece.building as usize].held.map_or(piece.building, |h| h.of);
                assert!(
                    of == lot.building || !piece.hull.overlaps(&inside),
                    "seed {seed}: building {} stands in a front yard",
                    piece.building
                );
            }
            // Straight out of its door: within a step of what is underfoot (the ground, its
            // steps), and from there down to its yard's far edge never more than a step at once.
            let fwd = forms::forward(lot.facing);
            let (cx, cz) = ((fp[0] + fp[2]) * 0.5, (fp[1] + fp[3]) * 0.5);
            let half = if lot.facing & 1 == 0 { (fp[3] - fp[1]) * 0.5 } else { (fp[2] - fp[0]) * 0.5 };
            let door =
                town.buildings[lot.building as usize].storeys(&town).iter().map(|s| s.floor).fold(f32::MAX, f32::min);
            let mut last = door;
            for k in 0..=50 {
                // Off the seams between pieces (a deck's edge, its steps' head), where neither holds a point.
                let d = half + 0.025 + k as f32 * 0.05;
                let (x, z) = (cx + fwd[0] * d, cz + fwd[1] * d);
                let tops =
                    town.pieces_in(&Aabb { min: Vec3::new(x, f32::MIN, z), max: Vec3::new(x, f32::MAX, z) }, 0.0);
                let under = tops
                    .iter()
                    .filter_map(|&q| town.pieces[q as usize].hull.top_at(x, z))
                    .filter(|t| *t <= last + 0.45)
                    .fold(land.surface_at(x, z).height, f32::max);
                assert!(
                    (under - last).abs() <= 0.45,
                    "seed {seed}: a step of {:.2} m {d:.2} m out of the door of {lot:?}",
                    under - last
                );
                last = under;
            }
        }
    }
    assert!(yards > 4, "houses keep front yards: {yards}");
}

// ---- measures ------------------------------------------------------------------------------------

#[test]
fn spans_divide_and_boxes_subtract_as_they_say() {
    use crate::forms::{Rounding, divide, rects_overlap, spaced, subtract};
    assert_eq!([Rounding::Down, Rounding::Nearest, Rounding::Up].map(|r| divide(10.0, 4.0, r)), [2, 3, 3]);
    assert_eq!(divide(-1.0, 4.0, Rounding::Up), 0, "a span of nothing or less holds none");
    // Merlons 0.5 long, three gaps between four: the first at the start, the last at the end.
    let starts: Vec<f32> = spaced(5.0, 0.5, 3).collect();
    assert_eq!(starts, [0.0, 1.5, 3.0, 4.5]);
    assert!(rects_overlap([0.0, 0.0, 2.0, 2.0], [1.9, 0.0, 3.0, 2.0], 0.0));
    assert!(!rects_overlap([0.0, 0.0, 2.0, 2.0], [1.96, 0.0, 3.0, 2.0], 0.05), "a sliver apart");
    // A box with a hole through its middle: the parts round it fill it but for the hole.
    let b = Aabb { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(4.0, 3.0, 1.0) };
    let hole = Aabb { min: Vec3::new(1.0, 0.5, -1.0), max: Vec3::new(2.0, 2.0, 2.0) };
    let mut out = Vec::new();
    subtract(b, hole, &mut out);
    let volume = |a: &Aabb| (a.max.x - a.min.x) * (a.max.y - a.min.y) * (a.max.z - a.min.z);
    assert_eq!(out.len(), 4, "either side across x, below and above: {out:?}");
    assert_eq!(out.iter().map(volume).sum::<f32>(), volume(&b) - 1.5);
    assert!(out.iter().all(|p| !p.overlaps(&hole)));
    out.clear();
    subtract(b, hole.translated(Vec3::new(10.0, 0.0, 0.0)), &mut out);
    assert_eq!(out, [b], "a hole elsewhere leaves the box whole");
}

/// The test town laid out within an edge: walled where the land does not close it, gated where
/// its roads out cross it, a ring street round its centre, homes inside and farmsteads outside,
/// a sparring ground kept open outside near a gate.
fn structured() -> Recipe {
    let patch = json!({
        "structure": {
            "edge": { "radius": [32, 62], "prefer": 0.6, "band": 3.5 },
            "wall": { "kind": "wall", "height": 3.5, "thickness": 1.2, "material": "stone", "joined": true },
            "court": 6,
            "rings": [ { "name": "ring", "road": "lane", "share": 0.55, "stray": 10 } ]
        },
        "growth": [ { "road": "lane", "spacing": 26, "reach": [0, 80], "side": "inside" } ],
        "districts": [
            { "name": "homes", "side": "inside" },
            { "name": "farms", "side": "outside", "archetypes": { "house": 1 }, "fill": 0.6, "color": "#80a040" }
        ],
        "resources": [
            { "name": "arena", "distance": [30, 120], "count": 1, "road": "lane", "radius": 7, "open": 4,
              "grade": true, "slope": [0, 0.45], "side": "outside", "anchor": "gate" }
        ]
    });
    Recipe::patched(&town_json().to_string(), &patch).unwrap()
}

/// Where the polyline `points` crosses `edge` (inside to outside or back), and whether the wall
/// stands there (rather than the land closing the town).
fn crossings(edge: &Boundary, points: &[[f32; 3]]) -> Vec<([f32; 2], bool)> {
    points
        .windows(2)
        .filter(|w| edge.contains(w[0][0], w[0][2]) != edge.contains(w[1][0], w[1][2]))
        .map(|w| {
            let at = [(w[0][0] + w[1][0]) * 0.5, (w[0][2] + w[1][2]) * 0.5];
            let nearest = (0..edge.points.len())
                .min_by(|&a, &b| {
                    let d = |k: usize| integra_math::plane::distance(edge.points[k], at);
                    d(a).total_cmp(&d(b))
                })
                .expect("an edge has points");
            (at, !edge.natural[nearest])
        })
        .collect()
}

#[test]
fn a_structured_town_keeps_within_its_edge_and_is_entered_through_its_gates() {
    let recipe = structured();
    let (mut walled, mut outside) = (0usize, 0usize);
    for seed in [3u64, 4, 5] {
        let land = Land::shape(&valley(), seed);
        let Planned { town, .. } = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        let again = Settlement::plan(&land, &recipe, &Blocks, seed, None).unwrap();
        assert_eq!(town.fingerprint(), again.town.fingerprint(), "seed {seed}: planned the same twice");
        let edge = town.boundary.as_ref().unwrap_or_else(|| panic!("seed {seed}: the town has an edge"));
        assert!(edge.contains(town.core[0], town.core[2]), "seed {seed}: the core is inside its edge");
        assert_eq!(edge.points.len(), edge.natural.len());
        // Every road out crosses the edge at a gate; no road crosses the wall but at a gate (the
        // land's own edge, water and slopes, may be crossed: a pier, a path up a hill).
        for (r, road) in town.roads.iter().enumerate() {
            for (at, walled) in crossings(edge, &road.points) {
                let gated = edge
                    .gates
                    .iter()
                    .any(|g| g.road == r as u32 && integra_math::plane::distance([g.at[0], g.at[2]], at) < 2.0);
                assert!(gated || !walled, "seed {seed}: road {r} crosses the wall at {at:?} with no gate");
            }
        }
        for x in &town.exits {
            let r = town.roads.iter().position(|road| {
                road.points.last().is_some_and(|e| (e[0] - x[0]).abs() < 1.5 && (e[2] - x[2]).abs() < 1.5)
            });
            let r = r.unwrap_or_else(|| panic!("seed {seed}: a road ends at exit {x:?}"));
            assert!(edge.gates.iter().any(|g| g.road == r as u32), "seed {seed}: the road out to {x:?} passes a gate");
        }
        // A gate's way through the wall runs along an axis, as the gates across it stand.
        for g in &edge.gates {
            assert!(
                g.out[0].abs() > 0.99 || g.out[1].abs() > 0.99,
                "seed {seed}: a gate's road runs square through the wall: {g:?}"
            );
        }
        for g in &edge.gates {
            let road = &town.roads[g.road as usize];
            let end = road.points.last().expect("a road");
            assert!(
                !edge.contains(end[0], end[2]) || road.points.iter().any(|q| !edge.contains(q[0], q[2])),
                "seed {seed}: a gate leads out"
            );
        }
        // Nothing stands across the wall, and a district's lots are on its side of the edge.
        let walls: Vec<[[f32; 2]; 2]> = (0..edge.points.len())
            .filter(|&k| !edge.natural[k])
            .map(|k| [edge.points[k], edge.points[(k + 1) % edge.points.len()]])
            .collect();
        for lot in &town.lots {
            let [x0, z0, x1, z1] = lot.footprint;
            let across = walls.iter().any(|[a, c]| {
                let steps = 20;
                (0..=steps).any(|k| {
                    let t = k as f32 / steps as f32;
                    let (x, z) = (a[0] + (c[0] - a[0]) * t, a[1] + (c[1] - a[1]) * t);
                    x > x0 && x < x1 && z > z0 && z < z1
                })
            });
            assert!(!across || lot.district == u8::MAX, "seed {seed}: a lot stands across the wall: {lot:?}");
            if let Some(d) = town.recipe.districts.get(lot.district as usize)
                && let Some(side) = d.side
            {
                let [cx, cz] = [(x0 + x1) * 0.5, (z0 + z1) * 0.5];
                let road = &town.roads[lot.road as usize];
                // Judged where its district was: just off the road it fronts, towards it.
                let near = road.points.iter().min_by(|a, b| {
                    let d = |q: &&[f32; 3]| (q[0] - cx) * (q[0] - cx) + (q[2] - cz) * (q[2] - cz);
                    d(a).total_cmp(&d(b))
                });
                let probe = near.map_or([cx, cz], |q| [(q[0] + cx) * 0.5, (q[2] + cz) * 0.5]);
                let inside = edge.contains(probe[0], probe[1]) || edge.contains(cx, cz);
                assert!(
                    inside == (side == recipe::Side::Inside) || edge.contains(cx, cz) == (side == recipe::Side::Inside),
                    "seed {seed}: a lot of `{}` on its side",
                    d.name
                );
            }
        }
        // Its wall: pieces only where the land does not close it, never on a road.
        for b in town.buildings.iter().filter(|b| matches!(b.what, What::Wall(_))) {
            walled += 1;
            for p in b.pieces(&town) {
                let c = p.hull.bounds.center();
                for road in &town.roads {
                    let near = road.points.iter().any(|q| {
                        let (dx, dz) = (q[0] - c.x, q[2] - c.z);
                        dx * dx + dz * dz < (road.width * 0.5) * (road.width * 0.5)
                    });
                    assert!(!near, "seed {seed}: a piece of the wall stands on a road: {:?}", p.hull.bounds);
                }
            }
        }
        // The sparring ground: always kept (a kept plot is sought on its side of the edge first,
        // on the other where its own has no room), levelled, its whole open ground clear of lots
        // and of any road but the one that comes to its rim, and of the scatter.
        let arena = recipe.resource("arena").unwrap() as u16;
        let site =
            town.resources.iter().find(|s| s.resource == arena).unwrap_or_else(|| panic!("seed {seed}: an arena"));
        outside += usize::from(!edge.contains(site.x, site.z));
        let open = site.radius + recipe.resources[arena as usize].open;
        for lot in &town.lots {
            let [x0, z0, x1, z1] = lot.footprint;
            let (nx, nz) = (site.x.clamp(x0, x1), site.z.clamp(z0, z1));
            let (dx, dz) = (nx - site.x, nz - site.z);
            assert!(dx * dx + dz * dz > open * open, "seed {seed}: a lot on the arena's open ground: {lot:?}");
        }
        for road in &town.roads {
            for q in &road.points {
                let (dx, dz) = (q[0] - site.x, q[2] - site.z);
                assert!(
                    dx * dx + dz * dz > (site.radius * site.radius),
                    "seed {seed}: a road across the arena's floor"
                );
            }
        }
        let clearing = town.clearings().into_iter().find(|c| c.x == site.x && c.z == site.z).expect("its clearing");
        assert_eq!(clearing.radius, open, "seed {seed}: its whole open ground is kept clear of the scatter");
    }
    assert!(walled > 0, "a wall stands where the land does not close the town");
    assert!(outside >= 1, "the arena is outside the wall where there is room: {outside} of 3");
}

#[test]
fn a_structure_is_checked() {
    let bad = |patch: Value| Recipe::patched(&town_json().to_string(), &patch).is_err();
    assert!(bad(json!({ "districts": [ { "name": "homes", "side": "inside" } ] })), "a side needs an edge");
    assert!(bad(json!({ "structure": { "edge": { "radius": [10, 80] } } })), "the edge is past the core's keep");
    assert!(
        bad(json!({ "structure": { "edge": { "radius": [40, 80] }, "rings": [ { "name": "r", "road": "lane" } ] } })),
        "a ring needs its line"
    );
    assert!(bad(json!({ "resources": [ { "name": "timber", "anchor": "gate" } ] })), "a gate anchor needs an edge");
    assert!(!bad(json!({ "structure": { "edge": { "radius": [40, 80] } } })));
}

/// A building's rooms, doors, stairs and windows are its ranges of the town's lists (held forms
/// included, a town handed over too); a stable key finds the building a scan finds; and the
/// pieces over a point ([`Settlement::pieces_at`]) hold every piece whose box is over it, in
/// order.
#[test]
fn a_building_s_records_are_its_ranges_and_a_town_answers_keys_and_points_as_scans_do() {
    let recipe = growing();
    let land = Land::shape(&valley(), 3);
    let Planned { town, .. } = Settlement::plan(&land, &recipe, &Blocks, 3, None).unwrap();
    let handed = town.bare().with_recipe(recipe.clone());
    let ranged = |range: &Range<u32>, of: &dyn Fn(usize) -> bool, len: usize| {
        (0..len).filter(|&k| of(k)).map(|k| k as u32).eq(range.clone())
    };
    let mut stairs = 0;
    for (i, b) in town.buildings.iter().enumerate() {
        let i = i as u32;
        assert!(ranged(&b.storeys, &|k| town.storeys[k].building == i, town.storeys.len()), "building {i}'s rooms");
        assert!(ranged(&b.doors, &|k| town.doors[k].building == i, town.doors.len()), "building {i}'s doors");
        assert!(ranged(&b.stairs, &|k| town.stairs[k].building == i, town.stairs.len()), "building {i}'s stairs");
        let windows = |k: usize| town.pieces[town.windows[k].piece as usize].building == i;
        assert!(ranged(&b.windows, &windows, town.windows.len()), "building {i}'s windows");
        stairs += b.stairs(&town).len();
        let first = town.buildings.iter().position(|o| o.stable == b.stable).map(|k| k as u32);
        assert_eq!(town.building_by_stable(b.stable), first);
        assert_eq!(handed.building_by_stable(b.stable), first, "a town handed over finds it too");
    }
    assert!(stairs > 0 && town.buildings.iter().any(|b| b.held.is_some()), "storeys above and held forms were planned");
    assert_eq!(town.building_by_stable(0x5eed), None);

    let mut r = integra_kernel::Random::seeded(5);
    let [x0, z0, x1, z1] = land.frame().bounds();
    let mut over = 0;
    for _ in 0..4000 {
        let (x, z) = (r.range(x0 - 20.0, x1 + 20.0), r.range(z0 - 20.0, z1 + 20.0));
        let at = town.pieces_at(x, z);
        assert!(at.windows(2).all(|w| w[0] < w[1]), "in order, once each");
        let b = |p: &Piece| p.hull.bounds;
        let covering = town.pieces.iter().enumerate().filter(|(_, p)| {
            let b = b(p);
            x >= b.min.x && x <= b.max.x && z >= b.min.z && z <= b.max.z
        });
        for (k, _) in covering {
            assert!(at.binary_search(&(k as u32)).is_ok(), "piece {k} is over ({x}, {z})");
            over += 1;
        }
    }
    assert!(over > 100, "{over} pieces found over the points asked");
}
