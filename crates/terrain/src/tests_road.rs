//! A road's land: a course in stretches, the river and the path along it, and what grows beside
//! them.

use serde_json::{Value, json};

use super::*;
use crate::course::Course;
use crate::num::sin_cos_turns;

/// A gorge a road and a river run through: narrows, a broad reach with an island, a ford.
fn road_json() -> Value {
    json!({
        "name": "test road",
        "size": [150, 360],
        "shape": {
            "base": 2,
            "layers": [ { "name": "hills", "scale": 40, "amplitude": 2, "octaves": 3 } ],
            "edges": { "width": 30, "height": 24, "sides": [1, 1, 0, 0] },
            "course": {
                "bends": [2, 2], "sway": 0.8, "margin": 24, "width": [26, 56],
                "profile": [[0, 0, 0], [1, -9, -7]],
                "steps": { "count": [1, 2], "height": [-4, -3], "sharp": 3, "skew": 4 },
                "mouths": { "length": 0.1, "width": 26, "swing": [16, 24], "walls": 0.7 },
                "stretches": [
                    { "name": "narrows", "length": [50, 65], "open": [0, 0.1], "walls": 0.5 },
                    { "name": "island", "length": [80, 95], "open": [0.8, 1], "river": { "width": 1.4, "island": [8, 12] } },
                    { "name": "ford", "length": [70, 85], "open": [0.4, 0.6], "river": { "crosses": true } },
                    { "name": "apart", "length": [60, 75], "open": [0.3, 0.6], "river": { "away": 1.8 } }
                ]
            },
            "path": { "offset": 7, "meander": { "scale": 50, "amount": 3 }, "width": 2.6, "shoulder": 3, "cut": 0.15,
                      "grade": 0.35, "landings": [[0.1, 9], [0.9, 9], [0.3, 6], [0.5, 6], [0.7, 6]] },
            "river": { "offset": -8, "meander": { "scale": 50, "amount": 3 }, "width": [5, 7], "depth": 1.6,
                       "sunk": 0.7, "step": 0.4, "bank": 3 }
        },
        "erosion": { "hydraulic": null, "talus": 1.0, "talus_passes": 2 },
        "water": { "min_area": 20, "min_depth": 0.4, "max_fraction": 0.05 },
        "moisture": { "base": 0.6 },
        "zones": {
            "jitter": { "scale": 20 },
            "rules": [
                { "name": "river", "water": true, "colors": ["#305070"] },
                { "name": "trail", "path": [0, 2], "colors": ["#806040"] },
                { "name": "cliff", "slope": [1.2, 100], "colors": ["#707070"] },
                { "name": "glade", "floor": [-1000, -16], "colors": ["#60a040"] },
                { "name": "forest", "colors": ["#205020"] }
            ]
        },
        "scatter": [
            { "name": "tree", "density": { "forest": 0.06, "glade": 0.004 }, "spacing": 4, "radius": 0.35, "height": 9,
              "solid": true, "scale": [0.3, 1.3], "max_slope": 0.9, "shore": [2, 1e9],
              "groves": { "spacing": 32, "radius": [13, 22], "chance": 0.8, "open": 0.05, "taper": 1 } },
            { "name": "boulder", "density": { "forest": 0.01, "glade": 0.01, "cliff": 0.02 }, "spacing": 5, "radius": 0.9,
              "height": 1.4, "solid": true, "scale": [0.6, 2], "rests": { "bury": 0.8 } },
            { "name": "stone", "density": { "forest": 1, "glade": 1, "cliff": 1 }, "spacing": 1, "radius": 0.4, "height": 0.4,
              "rests": { "bury": 0.9 }, "kin": { "of": ["boulder"], "count": [1, 3], "away": [0, 1.5] } },
            { "name": "trunk", "density": { "forest": 0.006 }, "spacing": 8, "radius": 1.6, "height": 1, "solid": true,
              "max_slope": 0.5, "rests": { "bury": 0.7, "long": 2 } },
            { "name": "stump", "density": { "forest": 1, "glade": 1 }, "spacing": 2, "radius": 0.6, "height": 0.5,
              "kin": { "of": ["trunk"], "count": [1, 1], "away": [0.2, 1], "end": true } },
            { "name": "fern", "density": { "forest": 0.2, "glade": 0.2 }, "spacing": 1, "radius": 0.3, "height": 0.6,
              "niche": { "light": [0.2, 0.4, 0.8, 0.95], "path": [3, 4, 1e9, 1e9] } }
        ]
    })
}

pub(super) fn road() -> Recipe {
    Recipe::from_value(road_json()).unwrap()
}

fn lands() -> Vec<Land> {
    (0..5).map(|seed| Land::shape(&road(), seed)).collect()
}

/// The water over a point, metres deep (0 on land).
fn wade(land: &Land, x: f32, z: f32) -> f32 {
    let s = land.surface_at(x, z);
    s.water.map_or(0.0, |w| (w - s.ground).max(0.0))
}

#[test]
fn a_course_goes_through_its_stretches_in_their_order_whichever_it_begins_with() {
    let recipe = road();
    let kinds = &recipe.shape.course.as_ref().unwrap().stretches;
    let mut firsts = Vec::new();
    for land in lands() {
        let c = land.course.as_ref().unwrap();
        let laid = &c.pace.laid;
        assert_eq!((laid[0].from, laid[laid.len() - 1].to), (0.0, 360.0), "end to end");
        assert!(laid.windows(2).all(|w| (w[0].to - w[1].from).abs() < 1e-3), "{laid:?}");
        assert!(laid[0].kind.is_none() && laid[laid.len() - 1].kind.is_none(), "a mouth at either end");
        let ring: Vec<usize> = laid.iter().filter_map(|l| l.kind).map(usize::from).collect();
        let step = (ring[1] + kinds.len() - ring[0]) % kinds.len();
        assert!(step == 1 || step == kinds.len() - 1, "one way round or the other: {ring:?}");
        assert!(ring.windows(2).all(|w| (w[0] + step) % kinds.len() == w[1]), "{ring:?}");
        firsts.push((ring[0], step));
        // As wide in the middle of each as its kind.
        for l in laid.iter().filter(|l| l.kind.is_some()) {
            let kind = &kinds[l.kind.unwrap() as usize];
            let row = land.ground.frame.nearest(0.0, 180.0 - (l.from + l.to) * 0.5).1;
            let open = (c.width[row] - 26.0) / 30.0;
            assert!(open > kind.open[0] - 0.25 && open < kind.open[1] + 0.25, "{}: {open}", kind.name);
        }
        assert!(c.width.iter().all(|w| (26.0..=56.0).contains(w)));
    }
    firsts.dedup();
    assert!(firsts.len() > 1, "no two roads begin alike: {firsts:?}");
}

#[test]
fn the_river_and_the_path_run_out_of_the_valley_and_never_up_its_end() {
    for land in lands() {
        let c = land.course.as_ref().unwrap();
        let (path, river) = (c.path.as_ref().unwrap(), c.river.as_ref().unwrap());
        // The river runs the whole length, falling (its pools, step by step) and never climbing.
        assert_eq!(river.line.points.len(), land.ground.frame.nz, "from edge to edge");
        let falls = river.surface.windows(2).all(|w| w[0] >= w[1]) || river.surface.windows(2).all(|w| w[0] <= w[1]);
        assert!(falls, "down all the way");
        // The path within its grade, end to end.
        let h: Vec<f32> = path.points.iter().map(|p| land.surface_at(p[0], p[1]).ground).collect();
        for (k, w) in h.windows(9).enumerate() {
            let run = path.s[k + 8] - path.s[k];
            assert!((w[8] - w[0]).abs() < 0.45 * run + 0.4, "row {k}: {} m in {run} m", w[8] - w[0]);
        }
        // Neither in a trench: 5 m beside its edge the ground on one side at least is within reach.
        for (line, half, most) in [(path, 1.3, 2.6), (&river.line, 3.5, 5.0)] {
            for k in (4..line.points.len() - 4).step_by(4) {
                let ([x, z], [tx, tz]) = (line.points[k], line.tangent(k));
                let here = land.surface_at(x, z).height;
                let at = |s: f32| land.surface_at(x + s * tz, z - s * tx).ground - here;
                let beside = at(half + 5.0).min(at(-half - 5.0));
                assert!(beside < most, "in a trench {beside} m deep at {x}, {z}");
            }
        }
    }
}

#[test]
fn the_path_crosses_the_river_at_a_ford_and_nowhere_else() {
    let mut fords = 0;
    for land in lands() {
        let c = land.course.as_ref().unwrap();
        let (path, river) = (c.path.as_ref().unwrap(), &c.river.as_ref().unwrap().line);
        let mut wet = 0;
        for &[x, z] in &path.points {
            let deep = wade(&land, x, z);
            assert!(deep <= 0.2, "{deep} m deep on the path at {x}, {z}");
            wet += usize::from(deep > 0.0);
        }
        let mut sides: Vec<bool> = path.points.iter().zip(&river.points).map(|(p, r)| p[0] > r[0]).collect();
        sides.dedup();
        assert_eq!(sides.len(), c.pace.fords.len() + 1, "it changes sides at its fords alone");
        assert_eq!(wet > 0, !c.pace.fords.is_empty(), "and wades there");
        fords += c.pace.fords.len();
    }
    assert!(fords > 0, "some road has a ford");
}

#[test]
fn an_island_parts_the_river_and_stands_dry() {
    let mut islands = 0;
    for land in lands() {
        let c = land.course.as_ref().unwrap();
        let river = &c.river.as_ref().unwrap().line;
        let most = c.pace.island.iter().fold(0.0f32, |a, &b| a.max(b));
        let Some(k) = c.pace.island.iter().position(|&i| i == most && i > 0.0) else { continue };
        let [x, z] = river.points[k];
        let [tx, tz] = river.tangent(k);
        let wet = |s: f32| wade(&land, x + s * tz, z - s * tx) > 0.0;
        let across: Vec<bool> = (-14..=14).map(|s| wet(s as f32)).collect();
        let mut runs = across.clone();
        runs.dedup();
        assert!(runs.windows(3).any(|w| w == [true, false, true]), "water, island, water: {across:?}");
        islands += 1;
    }
    assert!(islands > 0, "some road has an island");
}

#[test]
fn a_landing_is_level_where_it_must_be_and_no_disc() {
    for land in lands() {
        let path = land.course.as_ref().unwrap().path.as_ref().unwrap();
        for &[along, radius] in &land.recipe.shape.path.as_ref().unwrap().landings {
            let [cx, cz] = path.at(along).0;
            let level = land.surface_at(cx, cz).ground;
            // How far out from its middle the ground stays level, round it: but where the river runs by, whose
            // bank it ends at.
            let reach: Vec<f32> = (0..24)
                .map(|k| sin_cos_turns(k as f32 / 24.0))
                .filter(|(sin, cos)| {
                    (0..=6).all(|m| wade(&land, cx + cos * (radius + m as f32), cz + sin * (radius + m as f32)) == 0.0)
                })
                .map(|(sin, cos)| {
                    let off = |r: f32| (land.surface_at(cx + cos * r, cz + sin * r).ground - level).abs();
                    let mut r = 0.0;
                    while r < 3.0 * radius && off(r) < 0.45 {
                        r += 0.5;
                    }
                    r
                })
                .collect();
            let (low, high) = reach.iter().fold((f32::MAX, 0.0f32), |(a, b), &r| (a.min(r), b.max(r)));
            assert!(low >= radius - 0.5, "level {radius} m round it: {reach:?}");
            assert!(high > 1.25 * low, "its edge comes and goes: {reach:?}");
        }
    }
}

/// Standing water a path runs into is crossed on a causeway.
#[test]
fn a_path_through_a_mere_stays_dry() {
    let mut v = road_json();
    v["shape"]["river"] = Value::Null;
    v["shape"]["course"]["stretches"] = json!([]);
    v["shape"]["course"]["steps"] = Value::Null;
    v["shape"]["course"]["profile"] = json!([[0, 6, 6], [0.4, 0, 0], [0.6, 0, 0], [1, 6, 6]]);
    v["water"]["max_fraction"] = json!(0.3);
    let recipe = Recipe::from_value(v).unwrap();
    let mut crossed = 0;
    for seed in 0..4 {
        let land = Land::shape(&recipe, seed);
        let path = land.course.as_ref().unwrap().path.as_ref().unwrap();
        for (k, &[x, z]) in path.points.iter().enumerate() {
            assert!(wade(&land, x, z) <= 0.05, "seed {seed}: under water at {x}, {z}");
            let [tx, tz] = path.tangent(k);
            let beside = |s: f32| wade(&land, x + s * tz, z - s * tx) > 0.0;
            crossed += usize::from(beside(9.0) && beside(-9.0));
        }
    }
    assert!(crossed > 10, "a mere on both sides of it somewhere: {crossed}");
}

#[test]
fn zones_ask_for_the_floor_and_for_terraced_ground() {
    let land = Land::shape(&road(), 2);
    let glade = land.recipe.zone("glade").unwrap() as u8;
    let beyond = &land.course.as_ref().unwrap().beyond;
    let (mut glades, mut wrong) = (0, 0);
    for (k, &zone) in land.zones.data.iter().enumerate() {
        glades += usize::from(zone == glade);
        wrong += usize::from(zone == glade && beyond.data[k] > -16.0);
    }
    assert!(glades > 100 && wrong == 0, "{glades} glade, {wrong} off the open floor");

    let mut v = road_json();
    v["shape"]["terraces"] = json!([{ "name": "paddies", "step": 1.5, "mask": { "edge": 2, "from": 0, "to": 1 } }]);
    v["zones"]["rules"][3] = json!({ "name": "glade", "terraced": [0.5, 1], "colors": ["#60a040"] });
    let recipe = Recipe::from_value(v).unwrap();
    let cut = Land::shape(&recipe, 2);
    let fields = cut.zones.data.iter().filter(|&&z| z == glade).count();
    assert!(fields > 1000, "the terraced walls are fields: {fields}");
    let floor = &cut.course.as_ref().unwrap().beyond;
    let on_floor = cut.zones.data.iter().zip(&floor.data).filter(|&(&z, &b)| z == glade && b < 0.0).count();
    assert_eq!(on_floor, 0, "and the floor, which no terrace cuts, is not");
}

/// Dead level ground is as steep as 0 whatever the jitter: a trail asked to lie on what is no steeper
/// than 0.9 is unbroken over it.
#[test]
fn a_trail_is_drawn_unbroken_over_level_ground() {
    let mut v = road_json();
    v["shape"]["layers"][0]["amplitude"] = json!(0);
    v["shape"]["river"] = json!(null);
    v["shape"]["course"]["stretches"] = json!([]);
    v["zones"]["jitter"] = json!({ "scale": 20, "slope": 0.1, "path": 0.5 });
    v["zones"]["rules"][1]["slope"] = json!([0, 0.9]);
    let recipe = Recipe::from_value(v).unwrap();
    for seed in 0..3 {
        let land = Land::shape(&recipe, seed);
        let (trail, frame) = (recipe.zone("trail").unwrap() as u8, land.frame());
        let line = &land.course.as_ref().unwrap().path.as_ref().unwrap().points;
        let off = line.iter().filter(|p| {
            let (i, j) = frame.nearest(p[0], p[1]);
            land.zones.get(i, j) != trail
        });
        assert_eq!(off.count(), 0, "seed {seed}");
    }
}

#[test]
fn stands_are_old_in_the_middle_and_young_at_the_edge() {
    let land = &lands()[1];
    let props = land.scatter(&[]);
    let trees: Vec<&Prop> = props.items.iter().filter(|p| p.layer == 0).collect();
    assert!(trees.len() > 200, "{}", trees.len());
    // A tree with old ones all round it is old itself; the young are where the neighbours are few.
    let near = |t: &Prop| {
        trees.iter().filter(|o| ((o.x - t.x).powi(2) + (o.z - t.z).powi(2)).sqrt() < 9.0).count() as f32
            * t.scale.powi(2)
    };
    let mean = |v: Vec<f32>| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let old = mean(trees.iter().filter(|t| t.scale > 1.0).map(|t| near(t)).collect());
    let young = mean(trees.iter().filter(|t| t.scale < 0.6).map(|t| near(t)).collect());
    assert!(old > 1.5 * young, "old {old}, young {young}");
    for (i, a) in trees.iter().enumerate() {
        for b in &trees[..i] {
            let d = ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt();
            assert!(d >= 4.0 * 0.5 * (a.scale + b.scale) - 1e-3, "room for their size");
        }
    }
}

#[test]
fn what_rests_never_hangs_and_kin_stand_together() {
    for land in lands() {
        let props = land.scatter(&[]);
        let of = |layer: usize| props.items.iter().filter(move |p| p.layer as usize == layer);
        for p in of(1).chain(of(2)) {
            let r = props.radius(p) * 0.7;
            for k in 0..8 {
                let (sin, cos) = sin_cos_turns(k as f32 / 8.0);
                let ground = land.surface_at(p.x + cos * r, p.z + sin * r).ground;
                assert!(p.y <= ground + 1e-3, "it hangs {} m in the air", p.y - ground);
            }
        }
        // A trunk along the contour: the ground at its two ends all but level.
        for p in of(3) {
            let (sin, cos) = sin_cos_turns(p.yaw / std::f32::consts::TAU);
            let end = |s: f32| land.surface_at(p.x + s * cos, p.z - s * sin).ground;
            assert!((end(1.7) - end(-1.7)).abs() < 1.1 && p.y <= end(0.0) + 1e-3, "{} {}", end(1.7), end(-1.7));
        }
        let near = |p: &Prop, layer: usize, reach: f32| {
            of(layer)
                .any(|h| ((h.x - p.x).powi(2) + (h.z - p.z).powi(2)).sqrt() < reach + props.radius(h) + props.radius(p))
        };
        assert!(of(2).count() > 10 && of(2).all(|p| near(p, 1, 1.6)), "every stone by a boulder");
        assert!(of(4).all(|p| near(p, 3, 2.0)), "every stump by a trunk");
        // Nothing solid on the path; ferns in the light the crowns let through, off the trodden edge.
        let path = land.course.as_ref().unwrap().path_distance.as_ref().unwrap();
        let off = |p: &Prop| {
            let (i, j) = land.frame().nearest(p.x, p.z);
            path.get(i, j)
        };
        assert!(
            props.items.iter().filter(|p| props.layers[p.layer as usize].solid).all(|p| off(p) > 1.3 + props.radius(p))
        );
        assert!(of(5).count() > 100 && of(5).all(|p| off(p) >= 3.0 && near(p, 0, 9.0)), "ferns about the trees");
    }
}

/// The same recipe and seed, the same land and props, and none of the new options when they are not
/// asked for: a recipe without them reads back as it was written.
#[test]
fn a_road_is_the_same_every_time() {
    let (a, b) = (Terrain::generate(&road(), 9), Terrain::generate(&road(), 9));
    assert!(a.land == b.land && a.props == b.props);
    let plain = serde_json::to_string(&Recipe::from_value(super::tests::valley_json()).unwrap()).unwrap();
    for field in ["stretches", "mouths", "kin", "rests", "taper", "light", "terraced"] {
        assert!(!plain.contains(field), "`{field}` is written only where it is used: {plain}");
    }
}

/// The road with its island a view, `level` of its share of the climb left in it, its glade the view's
/// ground and no tree on it.
fn road_with_a_view(level: f32) -> Recipe {
    let mut v = road_json();
    v["shape"]["course"]["stretches"][1]["view"] = json!({ "beside": 12, "level": level });
    v["shape"]["course"]["steps"] = Value::Null;
    v["shape"]["layers"][0]["amplitude"] = json!(0);
    v["zones"]["rules"][3] = json!({ "name": "glade", "view": [-1000, 0], "colors": ["#60a040"] });
    v["zones"]["jitter"] = Value::Null;
    v["scatter"][0]["density"] = json!({ "forest": 0.06 });
    Recipe::from_value(v).unwrap()
}

#[test]
fn a_view_is_open_ground_along_every_line_between_two_points_of_its_path() {
    let mut seen = 0;
    for seed in 0..5 {
        let recipe = road_with_a_view(1.0);
        let land = Land::shape(&recipe, seed);
        let props = land.scatter(&[]);
        let course = land.course.as_ref().unwrap();
        let (path, out) = (course.path.as_ref().unwrap(), course.view.as_ref().unwrap());
        let edge = land.frame().bounds()[3];
        for view in &course.views {
            let laid = &course.pace.laid[view.stretch as usize];
            let on: Vec<[f32; 2]> = path
                .points
                .iter()
                .filter(|p| (laid.from + 10.0..=laid.to - 10.0).contains(&(edge - p[1])))
                .step_by(7)
                .copied()
                .collect();
            assert!(on.len() > 5, "{} points", on.len());
            // It ends with its stretch, however wide it is.
            for p in path.points.iter().filter(|p| !(laid.from - 2.0..=laid.to + 2.0).contains(&(edge - p[1]))) {
                assert!(view.out(p[0], p[1]) > 0.0, "seed {seed}: {p:?} is in a view past its end");
            }
            for a in &on {
                for b in &on {
                    for t in [0.2, 0.4, 0.6, 0.8] {
                        let (x, z) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                        let (i, j) = land.frame().nearest(x, z);
                        // The view was laid by the path as the course has it; the ground moved it since by
                        // no more than half a cell or so.
                        assert!(out.get(i, j) < -9.0, "seed {seed}: {x} {z} is {} m out", out.get(i, j));
                        let tree = |p: &&Prop| p.layer == 0 && (p.x - x).powi(2) + (p.z - z).powi(2) < 100.0;
                        assert!(
                            props.items.iter().find(tree).is_none(),
                            "seed {seed}: a tree stands in the view at {x} {z}"
                        );
                        seen += 1;
                    }
                }
            }
        }
    }
    assert!(seen > 1000, "{seen}");
}

#[test]
fn a_road_opens_and_closes_as_often_as_its_stretches_let_it() {
    let mut v = road_json();
    for k in [1, 3] {
        v["shape"]["course"]["stretches"][k]["view"] = json!({ "beside": 12 });
    }
    let recipe = Recipe::from_value(v).unwrap();
    let mut begins = std::collections::BTreeSet::new();
    for seed in 0..12 {
        let course = Land::shape(&recipe, seed).course.unwrap();
        let open: Vec<bool> = course.pace.laid.iter().map(|l| matches!(l.kind, Some(1 | 3))).collect();
        // Out of a closed mouth into a view, a neck between that and the next, and out of the last into
        // the other mouth: never a neck behind a mouth.
        let turns = open.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(turns >= 4, "seed {seed}: {:?}", course.pace.laid);
        assert!(open[1] && open[open.len() - 2], "seed {seed}: {:?}", course.pace.laid);
        begins.insert(course.pace.laid[1].kind);
    }
    assert!(begins.len() > 1, "no two roads need begin alike");
}

#[test]
fn a_view_that_is_level_leaves_its_climb_to_the_rest_of_the_road() {
    for seed in 0..5 {
        let (even, level) = (Land::shape(&road_with_a_view(1.0), seed), Land::shape(&road_with_a_view(0.0), seed));
        let [_, north, _, south] = even.frame().bounds();
        // The course's own heights along its line: what it falls inside the views, and in all.
        let fall = |land: &Land| {
            let course = land.course.as_ref().unwrap();
            let at = |k: usize| {
                let [x, z] = course.line.points[k];
                let (i, j) = land.frame().nearest(x, z);
                course.profile.get(i, j)
            };
            let last = course.line.points.len() - 1;
            let row = |m: f32| (((south - m - north) / land.frame().cell) as usize).min(last);
            let views = course.views.iter().map(|v| &course.pace.laid[v.stretch as usize]);
            let inside: f32 = views.map(|l| (at(row(l.from)) - at(row(l.to))).abs()).sum();
            (inside, (at(last) - at(0)).abs())
        };
        let ((a, whole), (b, still)) = (fall(&even), fall(&level));
        assert!((whole - still).abs() < 0.2, "seed {seed}: {whole} m, then {still} m in all");
        assert!(a > 1.0 && b < 0.25 * a, "seed {seed}: {a} m in its views, then {b} m");
    }
}

#[test]
fn what_is_set_out_in_rows_stands_in_them_turned_alike() {
    let mut v = road_json();
    v["scatter"] = json!([{ "name": "rice", "density": { "forest": 1 }, "spacing": 1.5, "radius": 0.7, "height": 0.6, "rows": true }]);
    let land = Land::shape(&Recipe::from_value(v).unwrap(), 3);
    let props = land.scatter(&[]);
    assert!(props.items.len() > 2000, "{}", props.items.len());
    let [x0, z0, ..] = land.frame().bounds();
    let within = |a: f32| (a / 1.5 - 0.5 - (a / 1.5 - 0.5).round()).abs() < 1e-3;
    for p in &props.items {
        assert!(within(p.x - x0) && within(p.z - z0) && p.yaw == 0.0, "{p:?}");
    }
}

#[test]
fn a_paddys_bed_is_puddled_level_under_its_water_and_the_rivers_is_left_alone() {
    let flooded = |bed: Option<f32>| {
        let mut v = super::tests::course_json();
        v["shape"]["terraces"][0]["mask"] = Value::Null;
        v["shape"]["terraces"][0]["bed"] = json!(bed);
        v["water"] = json!({ "min_area": 10, "min_depth": 0.1, "max_fraction": 0.2 });
        Land::shape(&Recipe::from_value(v).unwrap(), 5)
    };
    let (plain, puddled) = (flooded(None), flooded(Some(0.15)));
    assert!(plain.hydrology.lake == puddled.hydrology.lake, "the water lies where it did");
    let river = &puddled.course.as_ref().unwrap().river.as_ref().unwrap().pools;
    let (mut filled, mut left) = (0, 0);
    for (k, &l) in puddled.hydrology.lake.data.iter().enumerate() {
        let (before, after) = (plain.ground.heights.data[k], puddled.ground.heights.data[k]);
        if l == 0 || river.data[k] != 0 {
            assert!(before == after, "sample {k}");
            left += (l != 0) as usize;
            continue;
        }
        let deep = |h: f32| puddled.hydrology.lakes[l as usize - 1].level - h;
        assert!(deep(after) <= 0.1501 && after >= before, "sample {k}: {} m deep", deep(after));
        filled += (deep(before) > 0.3) as usize;
    }
    assert!(filled > 20 && left > 100, "{filled} filled up, {left} of the river");
    for (l, lake) in puddled.hydrology.lakes.iter().enumerate() {
        let wet = puddled.hydrology.lake.data.iter().zip(&puddled.ground.heights.data);
        let deepest = wet.filter(|(at, _)| **at as usize == l + 1).map(|(_, h)| lake.level - h).fold(0.0, f32::max);
        assert!((lake.depth - deepest).abs() < 1e-3, "{} m, its deepest {deepest}", lake.depth);
    }
}

#[test]
fn a_floor_that_runs_near_the_border_is_not_in_its_foot() {
    let mut walled = road();
    // Two thirds as much room beside the floor as the border is wide.
    walled.shape.edges =
        Some(serde_json::from_value(json!({ "width": 60, "height": 30, "sides": [1, 1, 0, 0] })).unwrap());
    walled.shape.course.as_mut().unwrap().margin = 20.0;
    let mut open = walled.clone();
    open.shape.edges = None;
    let frame = Frame::centred(walled.size, walled.cell);
    for seed in 0..4 {
        let (course, _) = Course::new(walled.shape.course.as_ref().unwrap(), &walled.shape, frame, seed);
        let [walled, open] = [&walled, &open].map(|recipe| crate::shape::shape(recipe, frame, seed, Some(&course)));
        let mut foot = 0;
        for (k, &beyond) in course.beyond.data.iter().enumerate() {
            let raised = walled.heights.data[k] - open.heights.data[k];
            assert!(beyond > 0.0 || raised == 0.0, "seed {seed}: the floor is raised {raised} m");
            foot += usize::from(raised > 10.0);
        }
        assert!(foot > 1000, "walls stand beyond it");
    }
}
