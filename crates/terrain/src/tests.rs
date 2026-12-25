//! The whole pipeline on a small valley recipe.

use serde_json::{Value, json};

use super::*;

pub(crate) fn valley_json() -> Value {
    json!({
        "name": "test valley",
        "size": [96, 96],
        "shape": {
            "base": 2,
            "layers": [
                { "name": "hills", "scale": 40, "amplitude": 3, "octaves": 4, "warp": { "scale": 50, "amount": 10 } },
                { "name": "ridges", "noise": "ridged", "scale": 40, "amplitude": 14,
                  "mask": { "scale": 60, "from": 0.2, "to": 0.6, "edge": 1.0 } }
            ],
            "edges": { "width": 20, "height": 10, "wobble": { "scale": 30, "amount": 0.3 } },
            "basins": { "count": [2, 2], "radius": [8, 10], "depth": [3, 4], "max_height": 8, "edge_margin": 24, "spacing": 30 }
        },
        "erosion": { "hydraulic": { "droplets": { "per_sample": 0.5 } }, "talus": 1.0, "talus_passes": 4 },
        "water": { "min_area": 20, "min_depth": 0.4, "max_fraction": 0.2 },
        "zones": {
            "jitter": { "scale": 15, "height": 1, "moisture": 0.05 },
            "rules": [
                { "name": "lake", "water": true, "colors": ["#305070"] },
                { "name": "shore", "shore": [-1, 2], "colors": ["#c0b080"] },
                { "name": "rock", "slope": [0.9, 100], "colors": ["#707070"] },
                { "name": "forest", "moisture": [0.5, 1], "colors": ["#205020", "#306030"] },
                { "name": "meadow", "colors": ["#60a040"] }
            ]
        },
        "scatter": [
            { "name": "tree", "density": { "forest": 0.05, "meadow": 0.005 }, "spacing": 3, "radius": 0.3,
              "height": 6, "solid": true, "scale": [0.8, 1.2], "max_slope": 0.8, "shore": [2, 1e9],
              "clumping": { "scale": 20, "amount": 0.6 } },
            { "name": "rock", "density": { "rock": 0.02, "meadow": 0.003 }, "spacing": 4, "radius": 0.6,
              "height": 1, "solid": true, "clearance": 0.5, "sink": 0.2 },
            { "name": "reed", "density": { "shore": 0.3 }, "spacing": 1, "radius": 0.1, "height": 1, "shore": [-1, 1] }
        ]
    })
}

fn valley() -> Recipe {
    Recipe::from_value(valley_json()).unwrap()
}

#[test]
fn a_site_toward_a_point_is_the_nearest_that_qualifies() {
    let land = Land::shape(&valley(), 1);
    let [x0, z0, x1, z1] = land.ground.frame.bounds();
    let corner = [x0, z1];
    let query =
        SiteQuery { radius: 3.0, max_slope: 0.4, max_rise: 1.5, pick: Pick::Toward(corner), ..SiteQuery::default() };
    let sites = site::find_sites(&land, &query, 1, 20.0, 9);
    let near = sites[0];
    let away = |s: &site::Site| (s.x - corner[0]).powi(2) + (s.z - corner[1]).powi(2);
    // Every qualifying spot (any pick finds them all, given room) is at least as far from the corner.
    let all = SiteQuery { pick: Pick::Random, ..query.clone() };
    for s in site::find_sites(&land, &all, 400, 0.0, 3) {
        assert!(away(&s) >= away(&near) - 1e-3, "{s:?} is nearer {corner:?} than {near:?}");
    }
    // Two toward opposite corners land in their own halves.
    let other = SiteQuery { pick: Pick::Toward([x1, z0]), ..query };
    let far = site::find_sites(&land, &other, 1, 20.0, 9)[0];
    assert!(near.x < (x0 + x1) / 2.0 && near.z > (z0 + z1) / 2.0, "{near:?}");
    assert!(far.x > (x0 + x1) / 2.0 && far.z < (z0 + z1) / 2.0, "{far:?}");
}

/// A valley along a bending course: walls, a stepped profile, a pocket, mesas, terraces, a path,
/// a river and a ramp.
pub(crate) fn course_json() -> Value {
    json!({
        "name": "test course",
        "size": [120, 320],
        "shape": {
            "base": 2,
            "layers": [
                { "name": "hills", "scale": 40, "amplitude": 2, "octaves": 3 },
                { "name": "crests", "noise": "ridged", "scale": 40, "amplitude": 10,
                  "mask": { "scale": 60, "from": 0.2, "to": 0.8, "edge": 1.0 } }
            ],
            "edges": { "width": 20, "height": 24, "wobble": { "scale": 30, "amount": 0.3 } },
            "course": {
                "bends": [2, 2], "sway": 0.8, "margin": 12, "width": [26, 34],
                "profile": [[0, 0, 0], [1, -6, -6]],
                "steps": { "count": [1, 1], "height": [-5, -5], "sharp": 3, "skew": 4 },
                "pockets": { "count": [1, 1], "length": [18, 22], "width": [10, 12] }
            },
            "late": [
                { "name": "mesa", "scale": 30, "amplitude": 1, "bias": 14, "octaves": 2,
                  "op": "max", "mask": { "scale": 26, "from": 0.35, "to": 0.4, "line": [-2, 14] } }
            ],
            "terraces": [ { "name": "paddies", "step": 1.5, "riser": 0.3, "lip": 0.2,
                            "mask": { "edge": 2.0, "from": 0.0, "to": 1.0 } } ],
            "path": { "offset": 6, "meander": { "scale": 50, "amount": 3 }, "width": 3, "shoulder": 3, "grade": 0.3 },
            "river": { "offset": -5, "width": [4, 6], "depth": 1.5, "sunk": 0.6, "step": 0.4, "bank": 3 }
        },
        "erosion": { "hydraulic": { "droplets": { "per_sample": 0.3 } }, "talus": 1.0, "talus_passes": 2 },
        "water": { "min_area": 20, "min_depth": 0.4, "max_fraction": 0.2 },
        "ramp": { "from": 0.3, "to": 0.7, "noise": { "scale": 30, "amount": 0.05 } },
        "zones": {
            "rules": [
                { "name": "bed", "water": true, "colors": ["#305070"] },
                { "name": "trail", "path": [0, 1.5], "colors": ["#a08060"], "far": ["#ffffff"] },
                { "name": "rock", "slope": [1.0, 100], "colors": ["#707070"] },
                { "name": "meadow", "colors": ["#60a040"], "far": ["#c0a040"] }
            ]
        },
        "scatter": [
            { "name": "near tree", "density": { "meadow": 0.05 }, "spacing": 3, "radius": 0.3, "height": 6, "ramp": [1, 0] },
            { "name": "far tree", "density": { "meadow": 0.05 }, "spacing": 3, "radius": 0.3, "height": 6, "ramp": [0, 1] }
        ]
    })
}

#[test]
fn a_course_bends_the_valley_and_its_floor_and_walls_follow_it() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let land = Land::shape(&recipe, 5);
    let course = land.course.as_ref().expect("a course");
    let frame = land.frame();
    // The floor along the line is lower than the walls beside it, wherever the line has swung.
    for along in [0.2, 0.45, 0.8] {
        let ([x, z], k) = course.line.at(along);
        let [tx, tz] = course.line.tangent(k);
        let floor = land.ground.height_at(x, z);
        let wall = |side: f32| {
            let reach = course.width[k] * 0.5 + 18.0;
            let (wx, wz) = (x + side * tz * reach, z - side * tx * reach);
            if frame.contains(wx, wz) { land.ground.height_at(wx, wz) } else { f32::MAX }
        };
        assert!(
            wall(1.0).min(wall(-1.0)) > floor + 6.0,
            "at {along}: floor {floor}, walls {} {}",
            wall(1.0),
            wall(-1.0)
        );
    }
}

#[test]
fn a_river_runs_downhill_in_pools_that_stand_in_their_channel() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let land = Land::shape(&recipe, 5);
    let river = land.course.as_ref().and_then(|c| c.river.as_ref()).expect("a river");
    assert!(river.levels.len() >= 3, "pools stepping down: {:?}", river.levels);
    assert!(river.levels.windows(2).all(|w| w[1] < w[0]), "each pool below the last: {:?}", river.levels);
    // Every pool is water the map knows: its points under a lake at its level.
    let mut wet = 0;
    for p in &river.line.points {
        if let Some(level) = land.water_at(p[0], p[1]) {
            wet += 1;
            assert!(river.levels.iter().any(|&l| (l - level).abs() < 1e-4) || level > 0.0);
        }
    }
    assert!(wet * 10 >= river.line.points.len() * 9, "the river is water along its line: {wet}");
    // No water stands above the dry ground beside it, but where it falls into the pool below.
    let near = river.line.field(land.frame());
    let (nx, nz) = (land.zones.nx, land.zones.nz);
    for j in 1..nz - 1 {
        for i in 1..nx - 1 {
            let id = land.hydrology.lake.get(i, j);
            if id == 0 {
                continue;
            }
            let level = land.hydrology.lakes[id as usize - 1].level;
            for (a, b) in [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)] {
                let n = &near[land.zones.index(a, b)];
                let falls = n.distance < 6.0 && river.surface[n.index] < level - 1e-3;
                if land.hydrology.lake.get(a, b) == 0 && !falls {
                    assert!(
                        land.ground.heights.get(a, b) >= level - 0.05,
                        "water at {level} beside ground {}",
                        land.ground.heights.get(a, b)
                    );
                }
            }
        }
    }
}

#[test]
fn a_path_runs_end_to_end_within_its_grade_on_its_own_ground() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let land = Land::shape(&recipe, 5);
    let course = land.course.as_ref().unwrap();
    let path = course.path.as_ref().expect("a path");
    let trail = recipe.zone("trail").unwrap();
    let mut on_trail = 0;
    for k in 1..path.points.len() {
        let (a, b) = (path.points[k - 1], path.points[k]);
        let rise = (land.ground.height_at(b[0], b[1]) - land.ground.height_at(a[0], a[1])).abs();
        let run = path.s[k] - path.s[k - 1];
        if land.water_at(b[0], b[1]).is_none() {
            assert!(rise <= 0.3 * run + 0.15, "at {k}: {rise} over {run}");
        }
        on_trail += usize::from(land.zone_at(b[0], b[1]) == trail);
    }
    assert!(on_trail * 4 > path.points.len() * 3, "the trail's own zone: {on_trail}");
    // Walkable from end to end.
    let walk = Walk { max_slope: 1.0, water: true, props: None };
    let (start, end) = (path.points[path.points.len() - 1], path.points[0]);
    assert!(site::reachable(&land, None, start, &walk).contains(end[0], end[1]));
}

#[test]
fn terraces_and_late_layers_keep_flat_treads_and_sharp_cliffs() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let land = Land::shape(&recipe, 5);
    // Treads: much of the walls' ground lies within a hand's breadth of a step (or a lip on one).
    let course = land.course.as_ref().unwrap();
    let (mut walls, mut on_step) = (0, 0);
    for (k, &b) in course.beyond.data.iter().enumerate() {
        let h = land.ground.heights.data[k];
        if b > 14.0 && land.slope.data[k] < 0.3 && h < 26.0 {
            walls += 1;
            let f = h / 1.5 - (h / 1.5).floor();
            on_step += usize::from(f < 0.12 || f > 0.97);
        }
    }
    assert!(walls > 200 && on_step * 2 > walls, "{on_step} of {walls} on a tread");
    // Mesas: sharp walls, steeper than talus leaves weathered ground.
    let steep = land.slope.data.iter().filter(|&&s| s > 2.5).count();
    assert!(steep > 50, "{steep} samples of cliff");
}

#[test]
fn terraces_never_cut_below_the_lowest_ground_they_step() {
    // Terraces kept to ground from a height that is no whole step (6 m, steps of 12): what lies
    // between it and the first step over it is a tread at 6 m, not ground cut down to 0 m (a
    // trench along every wall at that height, deep enough to fall into).
    let mut v = course_json();
    v["shape"]["terraces"] = json!([{ "name": "ledges", "step": 12, "riser": 0.15, "height": [6, 90] }]);
    // Nothing carved after the terraces, so the ground with them and without differs by them alone.
    for stage in ["path", "river"] {
        v["shape"].as_object_mut().unwrap().remove(stage);
    }
    v["zones"]["rules"].as_array_mut().unwrap().retain(|z| z["name"] != "trail");
    let plain = {
        let mut v = v.clone();
        v["shape"]["terraces"] = json!([]);
        Land::shape(&Recipe::from_value(v).unwrap(), 5)
    };
    let land = Land::shape(&Recipe::from_value(v).unwrap(), 5);
    let mut cut = 0;
    for (k, &h) in plain.ground.heights.data.iter().enumerate() {
        let stepped = land.ground.heights.data[k];
        if (6.5..10.0).contains(&h) {
            cut += 1;
            assert!(stepped >= 6.0 - 0.6, "ground at {h} cut down to {stepped}");
        }
    }
    assert!(cut > 50, "ground in the bottom tread's range: {cut}");
}

#[test]
fn terraces_are_cut_only_where_a_tread_stays_wide_and_within_reach_of_the_floor() {
    // Nothing carved after the terraces, so the ground with them and without differs by them alone.
    let mut v = course_json();
    for stage in ["path", "river"] {
        v["shape"].as_object_mut().unwrap().remove(stage);
    }
    v["shape"]["late"] = json!([]);
    v["zones"]["rules"].as_array_mut().unwrap().retain(|z| z["name"] != "trail");
    v["shape"]["terraces"] = json!([{ "name": "paddies", "step": 1.5, "riser": 0.3, "lip": 0.2, "tread": [4, 6], "above": [0.5, 1.5, 8, 12] }]);
    let plain = {
        let mut v = v.clone();
        v["shape"]["terraces"] = json!([]);
        Land::shape(&Recipe::from_value(v).unwrap(), 5)
    };
    let land = Land::shape(&Recipe::from_value(v).unwrap(), 5);
    let frame = land.frame();
    let (nx, nz) = (frame.nx, frame.nz);
    let h = &plain.ground.heights.data;
    let reach = (habitat::FLOOR_REACH / frame.cell).round() as usize;
    let above = habitat::above_floor(h, nx, nz, reach);
    // The slope across a tread's width (6 m) of the ground before.
    let r = (3.0 / frame.cell).round() as usize;
    let across = |i: usize, j: usize| {
        let (i0, i1, j0, j1) = (i.saturating_sub(r), (i + r).min(nx - 1), j.saturating_sub(r), (j + r).min(nz - 1));
        let gx = (h[j * nx + i1] - h[j * nx + i0]) / ((i1 - i0) as f32 * frame.cell);
        let gz = (h[j1 * nx + i] - h[j0 * nx + i]) / ((j1 - j0) as f32 * frame.cell);
        (gx * gx + gz * gz).sqrt()
    };
    let (mut steep, mut out_of_reach, mut farmland, mut cut) = (0, 0, 0, 0);
    for j in 0..nz {
        for i in 0..nx {
            let k = j * nx + i;
            let (slope, over) = (across(i, j), above[k]);
            let changed = land.ground.heights.data[k] != h[k];
            if slope > 1.5 / 4.0 * 1.01 {
                steep += 1;
                assert!(!changed, "cut on ground of slope {slope}: a tread under 4 m");
            } else if !(0.5..=12.0).contains(&over) {
                out_of_reach += 1;
                assert!(!changed, "cut {over} m above the floor");
            } else if slope < 1.5 / 6.0 && (1.5..=8.0).contains(&over) {
                farmland += 1;
                cut += usize::from((land.ground.heights.data[k] - h[k]).abs() > 0.05);
            }
        }
    }
    assert!(steep > 1000 && out_of_reach > 1000, "steep {steep}, out of reach {out_of_reach}");
    assert!(farmland > 500 && cut * 2 > farmland, "{cut} of {farmland} cut where farmers would");
}

#[test]
fn the_ramp_blends_one_end_into_the_other() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let terrain = Terrain::generate(&recipe, 5);
    let land = &terrain.land;
    let course = land.course.as_ref().unwrap();
    let start = course.line.at(0.05).0;
    let end = course.line.at(0.95).0;
    assert!(land.ramp_at(start[0], start[1]) < 0.01 && land.ramp_at(end[0], end[1]) > 0.99);
    // Each tree grows towards its own end and none past the blend at the other.
    for (layer, own) in [(0u16, 0.0f32), (1, 1.0)] {
        let all: Vec<&Prop> = terrain.props.items.iter().filter(|p| p.layer == layer).collect();
        let away = |p: &&&Prop| (land.along_at(p.x, p.z) - own).abs();
        let half = all.iter().filter(|p| away(p) < 0.5).count();
        let past = all.iter().filter(|p| away(p) > 0.8).count();
        assert!(
            all.len() > 20 && half * 4 > all.len() * 3 && past * 50 < all.len(),
            "layer {layer}: {half}, {past} of {}",
            all.len()
        );
    }
    let colors = mesh::colors(land);
    let meadow = recipe.zone("meadow").unwrap() as u8;
    let mean_red = |lo: f32, hi: f32| {
        let (mut sum, mut n) = (0.0, 0);
        for (k, &z) in land.zones.data.iter().enumerate() {
            let a = course.along.data[k];
            if z == meadow && a >= lo && a < hi {
                sum += colors.data[k][0];
                n += 1;
            }
        }
        sum / n.max(1) as f32
    };
    assert!(mean_red(0.85, 1.0) > mean_red(0.0, 0.15) * 2.0, "the far end is drawn in the far colours");
}

#[test]
fn a_course_map_is_the_same_for_a_seed_and_generates_in_bounded_time() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let start = std::time::Instant::now();
    let a = Land::shape(&recipe, 9);
    let took = start.elapsed();
    assert_eq!(a.fingerprint(), Land::shape(&recipe, 9).fingerprint());
    assert_ne!(a.fingerprint(), Land::shape(&recipe, 10).fingerprint());
    // A generous bound for a debug build on a busy machine: what it costs is reported.
    eprintln!("a 120 × 320 m course map took {took:?}");
    assert!(took.as_secs_f32() < 5.0, "{took:?}");
}

#[test]
fn course_stages_refuse_what_they_cannot_follow() {
    let mut v = course_json();
    v["shape"]["course"] = Value::Null;
    v["shape"].as_object_mut().unwrap().remove("course");
    let e = Recipe::from_value(v).unwrap_err();
    assert!(e.contains("course"), "{e}");
    let mut v = course_json();
    v["shape"]["terraces"][0]["riser"] = json!(0);
    assert!(Recipe::from_value(v).is_err());
    let mut v = course_json();
    v["scatter"][0]["ramp"] = json!([-1, 0]);
    assert!(Recipe::from_value(v).is_err());
}

/// Every noise of the ground has 1..=12 octaves, a mask's and a warp's as a layer's: an octave costs
/// a noise a sample, so a slipped digit is refused, not generated for an hour.
#[test]
fn every_noise_of_the_ground_has_a_bounded_number_of_octaves() {
    let late = |mask: Value| json!([{ "name": "rim", "scale": 20, "amplitude": 1, "mask": mask }]);
    let steps = |mask: Value| json!([{ "name": "steps", "step": 4, "mask": mask }]);
    let warp = |octaves: u32| json!({ "scale": 20, "amount": 5, "octaves": octaves });
    for octaves in [0, 1, 12, 13] {
        for (list, stage, at) in [
            ("layers", json!([{ "name": "a", "scale": 9, "amplitude": 1, "octaves": octaves }]), "(`a`).octaves"),
            (
                "layers",
                json!([{ "name": "a", "scale": 9, "amplitude": 1, "warp": warp(octaves) }]),
                "(`a`).warp.octaves",
            ),
            ("late", late(json!({ "scale": 20, "octaves": octaves })), "(`rim`).mask.octaves"),
            ("terraces", steps(json!({ "scale": 20, "octaves": octaves })), "(`steps`).mask.octaves"),
            ("terraces", steps(json!({ "scale": 20, "warp": warp(octaves) })), "(`steps`).mask.warp.octaves"),
        ] {
            let mut v = valley_json();
            v["shape"][list] = stage;
            match Recipe::from_value(v) {
                Ok(_) => assert!((1..=12).contains(&octaves), "{at}: {octaves} octaves pass"),
                Err(e) => assert!(!(1..=12).contains(&octaves) && e.contains(&format!("{at} must be 1..=12")), "{e}"),
            }
        }
    }
}

/// A mask's `edge` weight is of closeness to the border over `shape.edges`' width, so wherever the
/// mask is, a recipe without `shape.edges` is refused rather than drawn with a weight of nothing.
#[test]
fn a_mask_gathers_toward_the_border_only_where_the_recipe_has_edges() {
    let mask = json!({ "scale": 20, "edge": 1 });
    for (list, stage, at) in [
        ("layers", json!([{ "name": "a", "scale": 9, "amplitude": 1, "mask": mask }]), "(`a`).mask.edge"),
        ("late", json!([{ "name": "rim", "scale": 9, "amplitude": 1, "mask": mask }]), "(`rim`).mask.edge"),
        ("terraces", json!([{ "name": "steps", "step": 4, "mask": mask }]), "(`steps`).mask.edge"),
    ] {
        let mut v = valley_json();
        v["shape"][list] = stage;
        assert!(Recipe::from_value(v.clone()).is_ok(), "{list}");
        v["shape"]["layers"].as_array_mut().unwrap().retain(|l| list == "layers" || l["mask"]["edge"].is_null());
        v["shape"].as_object_mut().unwrap().remove("edges");
        let e = Recipe::from_value(v).expect_err(list);
        assert!(e.contains(&format!("{at} needs `shape.edges`")), "{e}");
    }
}

/// A footing on water is measured at the higher of the ground and the water: a lake's sample whose
/// ground stands over its surface (a bank) is that ground's, as for who walks ([`site::reachable`]).
#[test]
fn a_footing_on_water_is_measured_at_the_higher_of_the_ground_and_the_water() {
    // The valley made level ground, its one lake a single sample at (10, 10), its surface at `level`.
    let puddle = |level: f32| {
        let mut land = Land::shape(&valley(), 1);
        land.ground.heights.data.fill(0.0);
        land.slope.data.fill(0.0);
        land.hydrology.lake.data.fill(0);
        let (i, j) = land.frame().nearest(10.0, 10.0);
        land.hydrology.lake.set(i, j, 1);
        land.hydrology.lakes[0].level = level;
        land
    };
    // Under its bank the lake leaves the floor even; over it, it stands out.
    let under = site::footing(&puddle(-5.0), 10.0, 10.0, 3.0, 0.4, true);
    assert_eq!((under.level, under.rough, under.plane), (1.0, 0.0, [0.0; 3]));
    let over = site::footing(&puddle(5.0), 10.0, 10.0, 3.0, 0.4, true);
    assert!(over.level == 1.0 && over.rough > 4.0 && over.plane[0] > 0.0, "{over:?}");
    // Who does not run on water has no footing on that sample.
    assert!(site::footing(&puddle(-5.0), 10.0, 10.0, 3.0, 0.4, false).level < 1.0);
}

#[test]
fn a_ray_under_the_ground_meets_it_at_once_or_passes_as_it_asks() {
    use grid::{Start, march};
    let flat = |p: Vec3| p.y;
    let down = Vec3::new(0.0, -1.0, 0.0);
    let across = Vec3::new(1.0, 0.0, 0.0);
    // From over the ground, down onto it: the same either way.
    for start in [Start::Meets, Start::Passes] {
        let t = march(Vec3::new(0.0, 2.0, 0.0), down, 10.0, |_| 0.5, start, flat).expect("it meets the ground");
        assert!((t - 2.0).abs() < 1e-4, "{start:?}: {t}");
    }
    // From under it: at once, or not at all.
    let buried = Vec3::new(0.0, -1.0, 0.0);
    assert_eq!(march(buried, across, 10.0, |_| 0.5, Start::Meets, flat), Some(0.0));
    assert_eq!(march(buried, across, 10.0, |_| 0.5, Start::Passes, flat), None);
    // A solid that is there or not: a wall from x = 3, found between the steps.
    let wall = |p: Vec3| if p.x >= 3.0 { -1.0 } else { 1.0 };
    let t = march(Vec3::ZERO, across, 10.0, |_| 0.7, Start::Meets, wall).expect("it meets the wall");
    assert!((t - 3.0).abs() < 1e-4, "{t}");
}

#[test]
fn a_march_by_the_tops_is_the_march() {
    a_march_by_the_tops_of(&Land::shape(&valley(), 1));
}

/// The same along a road, whose river falls from pool to pool.
#[test]
fn a_march_by_the_tops_of_a_road_is_the_march() {
    a_march_by_the_tops_of(&Land::shape(&tests_road::road(), 1));
}

fn a_march_by_the_tops_of(land: &Land) {
    use grid::{Start, march};
    let tops = tops::Tops::of(land);
    let step = land.frame().cell * 0.5;
    let above = |p: Vec3| p.y - land.surface_at(p.x, p.z).height;
    let [x0, z0, x1, z1] = land.frame().bounds();
    let (low, high) = land.ground.range();
    // Numbers in 0..1 from a counter: the same rays every run.
    let mut n = 0u32;
    let mut unit = || {
        n += 1;
        num::hash2(7, n as i32, 0) as f32 / u32::MAX as f32
    };
    let (mut met, mut clear, mut buried) = (0, 0, 0);
    for k in 0..40_000 {
        // From over or just under the ground somewhere on the map (or a little off it), to a
        // point like it up to 60 m away: lines that skim the hills, go into them and miss them.
        let mut point = |near: Option<Vec3>| {
            let (x, z) = match near {
                Some(p) => (p.x + (unit() - 0.5) * 120.0, p.z + (unit() - 0.5) * 120.0),
                None => (num::lerp(x0 - 5.0, x1 + 5.0, unit()), num::lerp(z0 - 5.0, z1 + 5.0, unit())),
            };
            let over = match k % 4 {
                0 => unit() * 2.0 - 0.2,
                1 => unit() * 0.5,
                2 => unit() * (high - low),
                _ => unit() * 8.0 - 1.0,
            };
            Vec3::new(x, land.surface_at(x, z).height + over, z)
        };
        let from = point(None);
        let to = point(Some(from));
        let delta = to - from;
        let length = delta.length();
        // A unit direction as sight asks, and one that is not, as a camera might.
        let dir = if k % 7 == 0 { delta * 0.37 } else { delta * (1.0 / length) };
        let max_t = if k % 7 == 0 { 1.0 / 0.37 } else { length };
        for start in [Start::Meets, Start::Passes] {
            let slow = march(from, dir, max_t, |_| step, start, above);
            let fast = tops.march(land, from, dir, max_t, step, start);
            assert_eq!(slow.map(f32::to_bits), fast.map(f32::to_bits), "ray {k} from {from:?} along {dir:?}");
            match slow {
                Some(0.0) => buried += 1,
                Some(_) => met += 1,
                None => clear += 1,
            }
        }
    }
    // Every kind of line was among them.
    assert!(met > 5_000 && clear > 5_000 && buried > 1_000, "{met} met, {clear} clear, {buried} buried");
    // What is not a number, and what would not end, go the way they went.
    let nowhere = Vec3::new(f32::NAN, 5.0, 0.0);
    assert_eq!(tops.march(land, nowhere, Vec3::new(1.0, 0.0, 0.0), 10.0, step, Start::Meets), None);
    assert_eq!(tops.march(land, Vec3::new(0.0, high + 5.0, 0.0), Vec3::ZERO, 10.0, step, Start::Meets), None);
}

/// A border with `sides` rises only where they ask: the valley opens on the side its water leaves.
#[test]
fn a_valley_opens_on_the_side_its_border_leaves_low() {
    let mut v = valley_json();
    v["shape"]["edges"] = json!({ "width": 20, "height": 10, "sides": [1, 1, 1, 0] });
    let recipe = Recipe::from_value(v).unwrap();
    let frame = grid::Frame::centred(recipe.size, recipe.cell);
    let field = shape::shape(&recipe, frame, 4, None);
    let row = |j: usize| (0..frame.nx).map(|i| field.heights.get(i, j)).sum::<f32>() / frame.nx as f32;
    // North (-Z, row 0) walled, south (+Z, the last row) open.
    assert!(row(0) > row(frame.nz - 1) + 6.0, "north {} south {}", row(0), row(frame.nz - 1));
    // All sides at 1 is the border as it always was.
    let mut all = valley_json();
    all["shape"]["edges"]["sides"] = json!([1, 1, 1, 1]);
    let all = Recipe::from_value(all).unwrap();
    assert_eq!(all.fingerprint(), valley().fingerprint(), "the default is not written");
    assert_eq!(Land::shape(&all, 4).fingerprint(), Land::shape(&valley(), 4).fingerprint());
}

/// An `outline` puts a sheer wall where it is drawn, bays and all: a late layer takes the ground
/// down inside it and leaves it outside, on every bearing within a cell or two of the line.
#[test]
fn an_outline_puts_the_wall_where_it_is_drawn() {
    // A pit 8 m under the land (its base 2 m) inside a shape round (6, -4), the region noise a
    // fraction of a metre against its weight: 30 m out, a bay pushed out to 40 m north and a buttress in to 20 m
    // east, as twelve radii.
    let radii = [40.0_f32, 34.0, 30.0, 20.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 34.0];
    let mut v = valley_json();
    v["size"] = json!([128, 128]);
    v["shape"]["layers"] = json!([{ "name": "flat", "scale": 40, "amplitude": 0.5 }]);
    v["shape"]["edges"] = Value::Null;
    v["shape"]["basins"] = Value::Null;
    v["erosion"] = json!({});
    v["shape"]["late"] = json!([{
        "name": "pit", "scale": 20, "octaves": 1, "amplitude": 1e-6, "bias": -10e6, "op": "min",
        "mask": { "scale": 20, "outline": { "radii": radii, "weight": 20.0, "reach": 10.0 }, "at": [6, -4], "from": 9.25, "to": 10.75 }
    }]);
    let recipe = Recipe::from_value(v.clone()).unwrap();
    let field = Land::shape(&recipe, 5);
    let at = |x: f32, z: f32| field.ground.height_at(x, z);
    let outline = recipe::Outline { radii: radii.to_vec(), weight: 20.0, reach: 10.0 };
    for k in 0..48 {
        let t = k as f32 / 48.0;
        let (s, c) = (t * std::f32::consts::TAU).sin_cos();
        let line = outline.radius(t);
        // North is -Z, east +X: a bearing's way out.
        let (ox, oz) = (s, -c);
        let (inside, outside) = (line - 2.5, line + 2.5);
        assert!(at(6.0 + ox * inside, -4.0 + oz * inside) < -7.0, "inside the line at {t} ({line} m out)");
        assert!(at(6.0 + ox * outside, -4.0 + oz * outside) > -4.0, "outside the line at {t} ({line} m out)");
    }
    // The spline passes through its radii.
    assert!((outline.radius(0.0) - 40.0).abs() < 1e-4 && (outline.radius(0.25) - 20.0).abs() < 1e-4);
    // It is part of the recipe: drawn otherwise, another map.
    let mut other = recipe.clone();
    other.shape.late[0].mask.as_mut().unwrap().outline.as_mut().unwrap().radii[3] = 25.0;
    assert_ne!(other.fingerprint(), recipe.fingerprint());
    // Fewer than three radii, or `at` with nothing to measure from it, is refused.
    let mut bad = v.clone();
    bad["shape"]["late"][0]["mask"]["outline"]["radii"] = json!([30, 30]);
    assert!(Recipe::from_value(bad).unwrap_err().contains("three radii"));
    let mut bad = v;
    bad["shape"]["late"][0]["mask"]["outline"] = Value::Null;
    assert!(Recipe::from_value(bad).unwrap_err().contains("mask.at"));
}

/// With `floor`, the land beside a course grows while its floor is kept as shaped, to the bit.
#[test]
fn a_kept_course_floor_is_as_shaped_and_the_walls_grow() {
    let recipe = Recipe::from_value(course_json()).unwrap();
    let frame = grid::Frame::centred(recipe.size, recipe.cell);
    let spec = recipe.shape.course.as_ref().unwrap();
    let (course, _) = course::Course::new(spec, &recipe.shape, frame, 7);
    let shaped = shape::shape(&recipe, frame, 7, Some(&course));
    let evolve: recipe::Evolve =
        serde_json::from_value(json!({ "coarse": 3, "steps": 40, "erodibility": 6, "floor": 3 })).unwrap();
    let mut grown = shaped.clone();
    evolve::evolve(&mut grown, &evolve, None, Some(&course), None, 7);
    let (mut kept, mut changed) = (0, 0);
    for k in 0..shaped.heights.data.len() {
        let beyond = course.beyond.data[k];
        if beyond <= 0.0 {
            assert_eq!(grown.heights.data[k].to_bits(), shaped.heights.data[k].to_bits(), "the floor at {k}");
            kept += 1;
        } else if beyond > 6.0 && (grown.heights.data[k] - shaped.heights.data[k]).abs() > 0.5 {
            changed += 1;
        }
    }
    assert!(kept > 1000 && changed > 1000, "{kept} kept, {changed} grown");
    // It needs a course.
    let mut v = valley_json();
    v["evolve"] = json!({ "floor": 3 });
    assert!(Recipe::from_value(v).unwrap_err().contains("evolve.floor"));
}

/// `drained` puts the basins where the land's water gathers, and nowhere when none gathers that
/// much.
#[test]
fn basins_lie_where_the_water_gathers() {
    let with = |drained: f32| {
        let mut v = valley_json();
        v["shape"]["basins"]["drained"] = json!(drained);
        v["shape"]["basins"]["max_height"] = json!(1000);
        Land::shape(&Recipe::from_value(v).unwrap(), 3)
    };
    let mut none = valley_json();
    none["shape"]["basins"] = Value::Null;
    let none = Land::shape(&Recipe::from_value(none).unwrap(), 3);
    // More than the map drains: no basin.
    assert_eq!(with(1e9).ground.heights.data, none.ground.heights.data);
    // Where 100 m² drain: carved there, on the water's way.
    let land = with(100.0);
    assert_ne!(land.ground.heights.data, none.ground.heights.data);
    let flow = water::drainage(&none.ground.heights, 1.0, None).flow;
    for (k, (a, b)) in land.ground.heights.data.iter().zip(&none.ground.heights.data).enumerate() {
        // The deepest point of each basin is on (or a step from) a line that drains that much.
        if b - a > 2.5 {
            let (i, j) = flow.coords(k);
            let near = (i.saturating_sub(4)..(i + 5).min(flow.nx))
                .flat_map(|x| (j.saturating_sub(4)..(j + 5).min(flow.nz)).map(move |z| (x, z)))
                .any(|(x, z)| flow.get(x, z) >= 100.0);
            assert!(near, "a basin's floor at ({i}, {j}) away from the water");
        }
    }
}

/// The valley with `layers` for its scatter.
fn valley_with(layers: Value) -> Recipe {
    let mut v = valley_json();
    v["scatter"] = layers;
    Recipe::from_value(v).unwrap()
}

/// The valley grown to 192 m a side, with `layers` for its scatter: room for flats between the ridges, and
/// for stands with glades between them.
fn wide_valley_with(layers: Value) -> Recipe {
    let mut v = valley_json();
    v["size"] = json!([192, 192]);
    v["scatter"] = layers;
    Recipe::from_value(v).unwrap()
}

/// A layer of rocks as dense on every dry zone of the valley.
fn rocks() -> Value {
    json!({ "name": "rock", "density": { "rock": 0.04, "meadow": 0.04, "forest": 0.04, "shore": 0.04 },
            "spacing": 3, "radius": 0.5, "height": 1, "max_slope": 0.8, "shore": [0, 1e9] })
}

/// Of `props`, the share that steep ground (at least `from`) rises over by at least `rise` metres
/// within `reach`.
fn share_below_steep(land: &Land, props: &[Prop], from: f32, reach: f32, rise: f32) -> f32 {
    let frame = land.frame();
    let under = props
        .iter()
        .filter(|p| {
            let ground = land.ground.height_at(p.x, p.z);
            let (i0, j0) = frame.nearest(p.x - reach, p.z - reach);
            let (i1, j1) = frame.nearest(p.x + reach, p.z + reach);
            (j0..=j1).any(|j| {
                (i0..=i1).any(|i| {
                    let [x, z] = frame.position(i, j);
                    let near = (x - p.x) * (x - p.x) + (z - p.z) * (z - p.z) <= reach * reach;
                    near && land.slope.get(i, j) >= from && land.ground.heights.get(i, j) >= ground + rise
                })
            })
        })
        .count();
    under as f32 / props.len().max(1) as f32
}

#[test]
fn rocks_rest_below_steep_ground_not_on_it_nor_out_on_the_flats() {
    let mut falling = rocks();
    falling["fall"] = json!({ "from": 0.9, "repose": 0.6, "runout": 8, "full": 5 });
    let recipe = wide_valley_with(json!([falling]));
    let land = Land::shape(&recipe, 2);
    let fell = land.scatter(&[]);
    assert_eq!(fell, land.scatter(&[]), "the same every time");
    let even = Land { recipe: wide_valley_with(json!([rocks()])), ..land.clone() }.scatter(&[]);
    // Every rock lies on ground it would not roll off, and nearly all lie under steep ground.
    for p in &fell.items {
        let (i, j) = land.frame().nearest(p.x, p.z);
        assert!(land.slope.get(i, j) <= 0.8, "a rock on a slope of {}", land.slope.get(i, j));
    }
    // Steep ground rises over nearly all within 20 m, falling from there; over far fewer spread evenly.
    let (under, evenly) =
        (share_below_steep(&land, &fell.items, 0.9, 20.0, 2.0), share_below_steep(&land, &even.items, 0.9, 20.0, 2.0));
    assert!(
        fell.items.len() > 100 && under > 0.97 && under > evenly + 0.15,
        "{} rocks, {under} under steep ground ({evenly} spread evenly)",
        fell.items.len()
    );
}

#[test]
fn trees_stand_in_groves_with_glades_between() {
    let tree = json!({ "name": "tree", "density": { "forest": 0.05, "meadow": 0.05 }, "spacing": 3, "radius": 0.3,
                       "height": 6, "max_slope": 0.8, "shore": [2, 1e9] });
    let mut grown = tree.clone();
    grown["groves"] = json!({ "spacing": 24, "radius": [6, 11], "chance": 0.6, "open": 0.03 });
    let land = Land::shape(&wide_valley_with(json!([grown])), 4);
    let groves = land.scatter(&[]);
    let even = Land { recipe: wide_valley_with(json!([tree])), ..land.clone() }.scatter(&[]);
    // Clark and Evans' ratio: the mean distance to the nearest other tree over what it would be were as many
    // trees on the map scattered at random. Under one they huddle, over one they keep apart.
    let ratio = |props: &Props| {
        let n = props.items.len() as f32;
        let nearest = |p: &Prop| {
            props
                .items
                .iter()
                .filter(|q| *q != p)
                .map(|q| ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt())
                .fold(f32::MAX, f32::min)
        };
        props.items.iter().map(nearest).sum::<f32>() / n * 2.0 * (n / (192.0 * 192.0)).sqrt()
    };
    let (g, e) = (ratio(&groves), ratio(&even));
    assert!(
        groves.items.len() > 100 && g < 0.9 && g < 0.75 * e,
        "{} trees: {g} in groves, {e} evenly",
        groves.items.len()
    );
}

#[test]
fn bushes_thicken_along_the_woods_edges_and_keep_out_from_under_them() {
    let layers = json!([
        { "name": "tree", "density": { "forest": 0.06, "meadow": 0.06 }, "spacing": 3, "radius": 0.3, "height": 6,
          "max_slope": 0.8, "shore": [2, 1e9], "groves": { "spacing": 30, "radius": [8, 14], "chance": 0.5, "open": 0.0 } },
        { "name": "bush", "density": { "forest": 0.02, "meadow": 0.02 }, "spacing": 1.5, "radius": 0.3, "height": 1,
          "max_slope": 0.8, "shore": [1, 1e9], "edge": { "trees": [2, 3, 6, 9], "boost": 5 } }
    ]);
    let land = Land::shape(&valley_with(layers), 4);
    let props = land.scatter(&[]);
    let nearest_tree = |x: f32, z: f32| {
        props
            .items
            .iter()
            .filter(|p| p.layer == 0)
            .map(|p| ((p.x - x).powi(2) + (p.z - z).powi(2)).sqrt())
            .fold(f32::MAX, f32::min)
    };
    // Bushes per m² by the distance to the nearest trunk: under the crowns, along the edge, out in the open.
    let class = |d: f32| {
        if d < 1.5 {
            0
        } else if (3.0..6.0).contains(&d) {
            1
        } else if d > 11.0 {
            2
        } else {
            3
        }
    };
    let mut area = [0f32; 4];
    let frame = land.frame();
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let k = land.zones.index(i, j);
            if land.slope.data[k] <= 0.8 && land.hydrology.shore.data[k] >= 1.0 {
                let [x, z] = frame.position(i, j);
                area[class(nearest_tree(x, z))] += frame.cell * frame.cell;
            }
        }
    }
    let mut count = [0f32; 4];
    for p in props.items.iter().filter(|p| p.layer == 1) {
        count[class(nearest_tree(p.x, p.z))] += 1.0;
    }
    let density: Vec<f32> = (0..4).map(|c| count[c] / area[c].max(1.0)).collect();
    assert!(density[1] > 2.5 * density[2] && density[0] < 0.25 * density[1], "{density:?} ({count:?} in {area:?} m²)");
}

#[test]
fn settled_ground_keeps_wild_rocks_and_brush_their_distance() {
    let mut rock = rocks();
    rock["settled"] = json!(12);
    let mut bush = rocks();
    bush["name"] = json!("bush");
    bush["settled"] = json!(2);
    let land = Land::shape(&valley_with(json!([rock, bush])), 3);
    let frame = land.frame();
    let mut blocked = Grid::new(frame.nx, frame.nz, false);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let [x, z] = frame.position(i, j);
            blocked.set(i, j, x.abs() <= 15.0 && z.abs() <= 15.0);
        }
    }
    let props = land.scatter_avoiding(&[], &blocked);
    let off = |p: &Prop| {
        let (dx, dz) = ((p.x.abs() - 15.0).max(0.0), (p.z.abs() - 15.0).max(0.0));
        (dx * dx + dz * dz).sqrt()
    };
    // The distance is a chamfer's, a little over the true one.
    for (layer, settled) in [(0u16, 12.0f32), (1, 2.0)] {
        let nearest = props.items.iter().filter(|p| p.layer == layer).map(off).fold(f32::MAX, f32::min);
        assert!(nearest >= (settled + 0.5) / 1.09 - 0.5 && nearest < settled + 8.0, "layer {layer}: {nearest}");
    }
}

#[test]
fn a_niche_keeps_its_layer_within_its_bands() {
    let mut rock = rocks();
    rock["niche"] = json!({ "moisture": [0.4, 0.5, 1, 1], "above": [0, 0, 5, 8], "height": [0, 0, 0.5, 0.6] });
    let recipe = valley_with(json!([rock]));
    let land = Land::shape(&recipe, 2);
    let props = land.scatter(&[]);
    let habitat = habitat::Habitat::new(&land, &recipe, None);
    let (low, high) = land.ground.range();
    assert!(props.items.len() > 20, "{}", props.items.len());
    for p in &props.items {
        let (i, j) = land.frame().nearest(p.x, p.z);
        let k = land.zones.index(i, j);
        assert!(land.moisture.data[k] >= 0.4, "moisture {}", land.moisture.data[k]);
        assert!(habitat.above(p.x, p.z) <= 8.0, "above the floor by {}", habitat.above(p.x, p.z));
        assert!((land.ground.heights.data[k] - low) / (high - low) <= 0.6);
    }
}

#[test]
fn growth_options_refuse_what_makes_no_sense() {
    for bad in [
        json!({ "niche": { "moisture": [0.6, 0.5, 1, 1] } }),
        json!({ "groves": { "spacing": 10, "radius": [5, 3] } }),
        json!({ "groves": { "spacing": 10, "radius": [5, 8], "open": 1.5 } }),
        json!({ "edge": { "trees": [1, 2, 3, 4], "boost": 0.5 } }),
        json!({ "fall": { "runout": 0 } }),
        json!({ "fall": { "sort": 2 } }),
        json!({ "settled": -1 }),
    ] {
        let mut rock = rocks();
        for (k, v) in bad.as_object().unwrap() {
            rock[k] = v.clone();
        }
        let mut v = valley_json();
        v["scatter"] = json!([rock]);
        assert!(Recipe::from_value(v).is_err(), "{bad}");
    }
}

#[test]
fn a_ramp_draws_no_hard_line_where_the_course_bends() {
    // The ramp's steepest change between neighbouring samples, a metre.
    let steepest = |v: Value| {
        let land = Land::shape(&Recipe::from_value(v).unwrap(), 5);
        let (ramp, frame) = (land.ramp.as_ref().unwrap(), land.frame());
        let mut most = 0.0f32;
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                let here = ramp.get(i, j);
                if i + 1 < frame.nx {
                    most = most.max((ramp.get(i + 1, j) - here).abs() / frame.cell);
                }
                if j + 1 < frame.nz {
                    most = most.max((ramp.get(i, j + 1) - here).abs() / frame.cell);
                }
            }
        }
        (most, land)
    };
    // Off the bends the nearest point of the line leaps between legs, and the blend must not with it:
    // the whole change takes ten metres or more wherever it is steepest, twenty where it is evened out.
    let (sharp, _) = steepest(course_json());
    assert!(sharp < 0.1, "the ramp changes by {sharp} a metre");
    let mut v = course_json();
    v["ramp"]["smooth"] = json!(20);
    let (soft, land) = steepest(v);
    assert!(soft < 0.05 && soft < sharp, "evened out, by {soft} a metre");
    let course = land.course.as_ref().unwrap();
    let (start, end) = (course.line.at(0.05).0, course.line.at(0.95).0);
    assert!(land.ramp_at(start[0], start[1]) < 0.01 && land.ramp_at(end[0], end[1]) > 0.99);
    let mut v = course_json();
    v["ramp"]["smooth"] = json!(-1);
    assert!(Recipe::from_value(v).is_err());
}

/// Each hollow `land` has where `plain` had none (lowered over `by` metres, four-way connected):
/// its samples' positions.
fn hollows(land: &Land, plain: &Land, by: f32) -> Vec<Vec<[f32; 2]>> {
    let frame = land.frame();
    let (a, b) = (&land.ground.heights.data, &plain.ground.heights.data);
    let mut seen = vec![false; a.len()];
    let mut out = Vec::new();
    for start in 0..a.len() {
        if seen[start] || b[start] - a[start] <= by {
            continue;
        }
        let (mut stack, mut cells) = (vec![start], Vec::new());
        seen[start] = true;
        while let Some(k) = stack.pop() {
            let (i, j) = (k % frame.nx, k / frame.nx);
            cells.push(frame.position(i, j));
            let mut push = |n: usize| {
                if !seen[n] && b[n] - a[n] > by {
                    seen[n] = true;
                    stack.push(n);
                }
            };
            for (ok, n) in [
                (i > 0, k.wrapping_sub(1)),
                (i + 1 < frame.nx, k + 1),
                (j > 0, k.wrapping_sub(frame.nx)),
                (j + 1 < frame.nz, k + frame.nx),
            ] {
                if ok {
                    push(n);
                }
            }
        }
        out.push(cells);
    }
    out
}

/// How ragged a patch of samples (positions on a grid of `cell` metres) is: its perimeter squared
/// over 4π its area, 1 for a disc (each edge a cell long, at π/4 for a grid's stairs).
fn raggedness(cells: &[[f32; 2]], cell: f32) -> f32 {
    let key = |c: [f32; 2]| ((c[0] / cell).round() as i64, (c[1] / cell).round() as i64);
    let mut keys: Vec<(i64, i64)> = cells.iter().map(|&c| key(c)).collect();
    keys.sort_unstable();
    let edges: usize = keys
        .iter()
        .map(|&(i, j)| {
            [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)].iter().filter(|n| keys.binary_search(n).is_err()).count()
        })
        .sum();
    let (perimeter, area) = (edges as f32 * cell * std::f32::consts::FRAC_PI_4, cells.len() as f32 * cell * cell);
    perimeter * perimeter / (4.0 * std::f32::consts::PI * area)
}

#[test]
fn lobed_basins_are_hollows_run_together_that_only_lower_the_ground() {
    // Over six maps, each hollow carved (lowered over 0.3 m): how ragged its outline is (its
    // perimeter squared over 4π its area: 1 for a disc) and how many bottoms it has (samples lower
    // than all eight round them).
    let measure = |lobes: Option<Value>| {
        let (mut ragged, mut bottoms, mut n) = (0.0f32, 0usize, 0usize);
        for seed in 0..6u64 {
            let mut v = valley_json();
            v["shape"]["basins"]["lobes"] = lobes.clone().unwrap_or(Value::Null);
            let land = Land::shape(&Recipe::from_value(v.clone()).unwrap(), seed);
            v["shape"]["basins"] = Value::Null;
            let plain = Land::shape(&Recipe::from_value(v).unwrap(), seed);
            assert!(
                land.ground.heights.data.iter().zip(&plain.ground.heights.data).all(|(a, b)| a <= b),
                "a basin raised the ground"
            );
            let cell = land.frame().cell;
            let h = |c: [f32; 2], d: [f32; 2]| land.ground.height_at(c[0] + d[0] * cell, c[1] + d[1] * cell);
            let around =
                [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0]];
            for cells in hollows(&land, &plain, 0.3).into_iter().filter(|c| c.len() >= 30) {
                ragged += raggedness(&cells, cell);
                bottoms += cells.iter().filter(|&&c| around.iter().all(|&d| h(c, d) > h(c, [0.0, 0.0]))).count();
                n += 1;
            }
        }
        assert!(n >= 6, "{n} hollows");
        (ragged / n as f32, bottoms as f32 / n as f32)
    };
    let (round, one) = measure(None);
    let (lobed, several) = measure(Some(json!({ "count": [3, 4], "spread": 1.2, "warp": 0.6 })));
    assert!(round < 1.4 && one < 1.5, "a round basin: ragged {round}, {one} bottoms");
    assert!(lobed > 1.5 && lobed > round * 1.25 && several >= 2.0, "a lobed basin: ragged {lobed}, {several} bottoms");
}

#[test]
fn a_pond_is_the_one_water_of_a_dry_land() {
    let mut v = course_json();
    v["shape"]["river"] = Value::Null;
    v["shape"]["pond"] = json!({ "radius": [8, 8], "depth": 1.6, "along": [0.2, 0.8], "inside": -4, "clear": 3, "max_slope": 0.6, "bank": 3.5 });
    v["water"] = json!({ "min_area": 1e9, "min_depth": 0.4, "max_fraction": 0.001 });
    let land = Land::shape(&Recipe::from_value(v).unwrap(), 5);
    let [cx, cz, radius] = land.course.as_ref().unwrap().pond.expect("a pond");
    assert_eq!(land.hydrology.lakes.len(), 1, "no other hollow holds water");
    let lake = &land.hydrology.lakes[0];
    assert!(lake.depth > 1.5 && lake.area > 2.0 * radius * radius, "{lake:?}");
    let s = land.surface_at(cx, cz);
    assert!(s.water.is_some_and(|w| w - s.ground > 1.0), "deep in its middle");
    // What it holds stands no higher than the land round it.
    for (k, &l) in land.hydrology.lake.data.iter().enumerate() {
        if l != 0 {
            assert!(land.ground.heights.neighbours8(k).all(|(n, _)| {
                land.hydrology.lake.data[n] != 0 || land.ground.heights.data[n] >= lake.level - 1e-3
            }));
        }
    }
}

#[test]
fn a_pond_has_a_natural_shore_a_shallow_shelf_and_a_deep_side() {
    // The river out of its way: the floor has room for it beside the path.
    let mut plain = course_json();
    plain["shape"]["river"] = Value::Null;
    let mut v = plain.clone();
    let plain = Land::shape(&Recipe::from_value(plain).unwrap(), 5);
    v["shape"]["pond"] = json!({ "radius": [8, 8], "depth": 1.6, "along": [0.2, 0.8], "inside": -4, "clear": 3, "max_slope": 0.6, "bank": 3.5 });
    let land = Land::shape(&Recipe::from_value(v).unwrap(), 5);
    let [cx, cz, radius] = land.course.as_ref().unwrap().pond.expect("a pond");
    assert!(
        land.ground.heights.data.iter().zip(&plain.ground.heights.data).all(|(a, b)| a <= b),
        "the pond raised the ground"
    );
    // Its water: each sample under standing water within reach of its shore, and how deep.
    let frame = land.frame();
    let mut wet = Vec::new();
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let [x, z] = frame.position(i, j);
            let (dx, dz) = (x - cx, z - cz);
            let d = (dx * dx + dz * dz).sqrt();
            let ground = land.ground.heights.get(i, j);
            if let Some(level) = land.water_at(x, z).filter(|&l| d < radius * 1.5 && l - ground > 0.05) {
                wet.push((dx, dz, level - ground));
                // Its water, where it lowered the ground, keeps `clear` off the path's line.
                if ground < plain.ground.heights.get(i, j) - 0.05 {
                    let path = land.course.as_ref().unwrap().path_distance.as_ref().unwrap().get(i, j);
                    assert!(path >= 3.0 - frame.cell, "the pond's water {path} m from the path");
                }
            }
        }
    }
    let (deep_x, deep_z, deepest) = wet.iter().copied().fold((0.0, 0.0, 0.0f32), |m, w| if w.2 > m.2 { w } else { m });
    assert!(deepest >= 1.6 * 0.95, "deepest water {deepest} m");
    let off = (deep_x * deep_x + deep_z * deep_z).sqrt();
    assert!(off > 0.15 * radius, "deepest {off} m off the middle: not to one side");
    let shallow = wet.iter().filter(|w| w.2 < 1.6 * 0.5).count();
    assert!(shallow * 5 > wet.len(), "{shallow} of {} samples on the shelf", wet.len());
    // Its shore's reach from the middle, in sixteen sectors: bays and points, not a ring.
    let mut reach = [0.0f32; 16];
    for &(dx, dz, _) in &wet {
        let sector = (((dz.atan2(dx) / std::f32::consts::TAU + 1.0) * 16.0) as usize) % 16;
        reach[sector] = reach[sector].max((dx * dx + dz * dz).sqrt());
    }
    let (near, far) = reach.iter().fold((f32::MAX, 0.0f32), |(a, b), &r| (a.min(r), b.max(r)));
    assert!(near > 0.4 * radius && far > near * 1.25, "the shore reaches {near}..{far} m from the middle");
}

#[test]
fn a_warped_mask_lays_its_patches_out_ragged() {
    // Pools let into the valley by a late layer, its mask read straight and through a warp.
    let shape = |warp: Option<Value>, seed: u64| {
        let mut v = valley_json();
        v["shape"]["basins"] = Value::Null;
        let plain = Land::shape(&Recipe::from_value(v.clone()).unwrap(), seed);
        let mut mask = json!({ "scale": 22, "from": 0.1, "to": 0.14 });
        if let Some(w) = warp {
            mask["warp"] = w;
        }
        v["shape"]["late"] =
            json!([{ "name": "pools", "scale": 30, "amplitude": 0.5, "bias": -1.6, "op": "min", "mask": mask }]);
        (Land::shape(&Recipe::from_value(v).unwrap(), seed), plain)
    };
    let ragged = |warp: Option<Value>| {
        let (mut sum, mut n) = (0.0f32, 0usize);
        for seed in 0..4u64 {
            let (land, plain) = shape(warp.clone(), seed);
            for cells in hollows(&land, &plain, 0.3).into_iter().filter(|c| c.len() >= 30) {
                sum += raggedness(&cells, land.frame().cell);
                n += 1;
            }
        }
        assert!(n >= 8, "{n} pools");
        sum / n as f32
    };
    let straight = ragged(None);
    let warped = ragged(Some(json!({ "scale": 20, "amount": 16 })));
    assert!(warped > straight * 1.15, "ragged {warped} warped, {straight} straight");
    // No bend at all: the same land.
    let (a, _) = shape(None, 7);
    let (b, _) = shape(Some(json!({ "scale": 16, "amount": 0 })), 7);
    assert_eq!(a.ground.heights.data, b.ground.heights.data);
}

#[test]
fn a_mask_with_a_height_band_keeps_its_layer_to_that_ground() {
    // A late layer lowering the valley to 1 m wherever its mask allows, kept to ground under 4 m.
    let mut v = valley_json();
    v["shape"]["basins"] = Value::Null;
    let plain = Land::shape(&Recipe::from_value(v.clone()).unwrap(), 2);
    v["shape"]["late"] = json!([{ "name": "flats", "scale": 30, "amplitude": 0.1, "bias": -10, "op": "min",
                                  "mask": { "scale": 40, "from": -1, "to": -0.9, "height": [-1000, -1000, 3, 4] } }]);
    let land = Land::shape(&Recipe::from_value(v.clone()).unwrap(), 2);
    let (mut high, mut lowered) = (0, 0);
    for (a, b) in land.ground.heights.data.iter().zip(&plain.ground.heights.data) {
        if *b >= 4.0 {
            high += 1;
            assert_eq!(a, b, "ground {b} m high lowered to {a}");
        } else if *b < 3.0 {
            lowered += usize::from(*a < b - 0.1);
        }
    }
    assert!(high > 500 && lowered > 500, "{high} samples high, {lowered} low ones lowered");
    v["shape"]["late"][0]["mask"]["height"] = json!([0, 5, 4, 6]);
    assert!(Recipe::from_value(v).unwrap_err().contains("mask.height"));
}

/// A blur averages each sample with the samples round it that there are: a corner with three, an
/// edge sample with five, so a level grid stays level to its edges.
#[test]
fn a_blur_averages_each_sample_with_the_samples_round_it_that_there_are() {
    let level = zones::blur(&Grid::new(5, 4, 0.5));
    assert!(level.data.iter().all(|&v| v == 0.5), "{:?}", level.data);
    let mut spike = Grid::new(4, 4, 0.0);
    spike.set(0, 0, 1.0);
    let blurred = zones::blur(&spike);
    let read = [(0, 0), (1, 0), (0, 1), (1, 1), (2, 2)].map(|(i, j)| blurred.get(i, j));
    assert_eq!(read, [1.0 / 4.0, 1.0 / 6.0, 1.0 / 6.0, 1.0 / 9.0, 0.0]);
}

/// Round a lone source, the eight samples next to it are a cell away across a side and √2 cells
/// across a corner, whichever corner.
#[test]
fn the_samples_round_a_source_are_a_cell_away_across_a_side_and_a_diagonal_across_a_corner() {
    let mut sources = vec![false; 9];
    sources[4] = true;
    let (side, corner) = (2.0, std::f32::consts::SQRT_2 * 2.0);
    let expected = vec![corner, side, corner, side, 0.0, side, corner, side, corner];
    assert_eq!(water::distance(3, 3, &sources, 2.0), expected);
}

/// The water over a point is the level of the lake [`Land::lake_at`] names there, at every cell's
/// middle: under a lake wherever one is at any corner of its cell, the far one alone too.
#[test]
fn the_water_over_a_point_is_the_level_of_the_lake_there() {
    let land = Land::shape(&valley(), 1);
    let frame = land.frame();
    let mut wet = 0;
    for j in 0..frame.nz - 1 {
        for i in 0..frame.nx - 1 {
            let [x, z] = frame.position(i, j);
            let (x, z) = (x + frame.cell * 0.5, z + frame.cell * 0.5);
            let lake = land.lake_at(x, z).map(|id| land.hydrology.lakes[id as usize - 1].level);
            assert_eq!(land.water_at(x, z), lake, "cell ({i}, {j})");
            wet += usize::from(lake.is_some());
        }
    }
    assert!(wet > 50, "{wet} cells under a lake");
}

/// What [`Land::over`] says of a rectangle is never less than what is there: of a rectangle in
/// each cell, every corner's zone is among those it names, and where a lake is it says one may be.
#[test]
fn what_over_says_of_a_rectangle_is_never_less_than_what_is_there() {
    let land = Land::shape(&valley(), 1);
    let frame = land.frame();
    let c = frame.cell;
    for j in 0..frame.nz - 1 {
        for i in 0..frame.nx - 1 {
            let [x, z] = frame.position(i, j);
            let (x0, z0, x1, z1) = (x + 0.1 * c, z + 0.1 * c, x + 0.9 * c, z + 0.9 * c);
            let over = land.over([x0, z0, x1, z1]);
            for (px, pz) in [(x0, z0), (x1, z0), (x0, z1), (x1, z1)] {
                let zone = land.zone_at(px, pz).min(usize::from(Over::REST));
                assert!(over.zones & (1u64 << zone) != 0, "zone {zone} at ({px}, {pz}) in cell ({i}, {j})");
                assert!(over.lake || land.lake_at(px, pz).is_none(), "a lake at ({px}, {pz}) in cell ({i}, {j})");
            }
        }
    }
}
