use crate::math::v3;
use crate::{Detail, Recipe, Shading, build, order};

#[test]
fn lod_tracks_focal_length_in_render_pixels() {
    let fov = 60f32.to_radians();
    let reference = Detail::projection_scale(fov, 1080);
    assert!((reference - 1.0).abs() < 1e-6);
    let low = Detail::projection_scale(fov, 540);
    let zoom = Detail::projection_scale(2.0 * (0.5 * (fov * 0.5).tan()).atan(), 1080);
    assert!((low - 0.5).abs() < 1e-6);
    assert!((zoom - 2.0).abs() < 1e-6);
    // Same apparent size after doubling both distance and focal length: same chosen detail,
    // including small shrubs and the transition to an impostor.
    for height in [0.5, 3.0, 12.0] {
        for distance in [8.0, 20.0, 60.0, 150.0, 500.0] {
            let wanted = Detail::at(distance / reference, height);
            assert_eq!(wanted, Detail::at(2.0 * distance / zoom, height));
            assert_eq!(wanted, Detail::at(0.5 * distance / low, height));
        }
        assert!((Detail::horizon_from(height) * zoom - 2.0 * Detail::horizon_from(height)).abs() < 1e-3);
    }
    assert_eq!(Detail::at(25.0 / low, 8.0), Detail::Far);
    assert_eq!(Detail::at(25.0 / reference, 8.0), Detail::Full);
}

/// A boulder, a shrub, a stand of bamboo and a bed of ripe rice, as a game writes them.
fn recipes() -> Vec<Recipe> {
    let rock = r##"{ "name": "boulder", "rock": { "size": [2.1, 1.6, 1.7], "colors": ["#5d5b56", "#6d6a63"],
        "moss": { "color": "#46552a", "amount": 0.6 } } }"##;
    let tree = r##"{ "name": "shrub", "plant": {
        "height": [0.15, 0.22],
        "trunk": { "radius": 0.04, "taper": 0.6, "flare": 0.3, "colors": ["#4a4036"], "sides": 5 },
        "branches": [
          { "count": [10, 14], "from": 0.0, "to": 1.0, "angle": [28, 72], "length": [0.42, 0.6], "radius": 0.7, "sides": 4 },
          { "count": [5, 7], "from": 0.25, "to": 1.0, "angle": [30, 65], "length": [0.22, 0.36], "radius": 0.6, "sides": 3 }
        ],
        "leaves": { "pattern": "broad", "size": [0.28, 0.25], "density": 18, "levels": [1, 2], "angle": [30, 75],
          "colors": ["#38521f"] } } }"##;
    let stand = r##"{ "name": "bamboo", "plant": {
        "height": [8, 10],
        "culms": { "count": [4, 6], "radius": 0.9, "gap": 0.3, "thick": [0.04, 0.06], "lean": 5, "nod": [0.4, 1.5],
          "sections": [0.15, 0.35], "scar": "#444433", "wax": "#c3cbb4", "ages": [
            { "weight": 3, "colors": ["#66803a", "#5d7834"], "wax": 0.5 },
            { "weight": 1, "height": [0.5, 0.7], "colors": ["#a08a5c"], "leafy": false } ] },
        "branches": [
          { "count": [16, 20], "from": 0.45, "whorls": 2, "angle": [40, 60], "length": [1.0, 1.6], "droop": 0.3, "radius": 0.2, "sides": 3 } ],
        "leaves": { "pattern": "broad", "size": [0.6, 0.25], "density": 4, "tips": true, "angle": [20, 60],
          "colors": ["#4f6d2a"] } } }"##;
    let rice = r##"{ "name": "rice", "plant": {
        "height": [0.6, 0.7],
        "blades": { "count": [9, 12], "width": [0.012, 0.02], "bend": 0.3, "radius": 0.04, "colors": ["#a5964a"],
          "ears": { "count": [5, 8], "length": 0.2, "width": 0.05, "droop": 0.8, "colors": ["#c9a24c"] },
          "planted": { "rows": [5, 6], "spacing": [0.3, 0.22], "stray": 0.02 } } } }"##;
    [rock, tree, stand, rice].map(|t| Recipe::from_json(t).expect("a prop recipe")).to_vec()
}

#[test]
fn parts_leave_in_drawing_order() {
    for recipe in recipes() {
        for detail in Detail::ALL {
            let prop = build(&recipe, 3, detail);
            for part in &prop.parts {
                // Vertices by first use.
                let mut next = 0;
                for &i in &part.indices {
                    assert!(i <= next, "{} {detail:?} {:?}: vertex {i} before {next}", recipe.name, part.shading);
                    next = next.max(i + 1);
                }
                // About one transform per vertex in the cache the order is tuned for.
                let stats = order::stats(&part.indices, part.vertices.len());
                assert!(stats.fifo_atvr < 1.4, "{} {detail:?} {:?}: {stats:?}", recipe.name, part.shading);
            }
        }
    }
}

#[test]
fn a_seed_grows_the_same_stream() {
    // Props draw from the shared generator salted with their own constant: the numbers a seed
    // gives must not move, or every plant and rock changes.
    let mut r = crate::math::seeded(7);
    assert_eq!([r.next_u64(), r.next_u64()], [0xDE18_BA9E_4BC6_EC06, 0x6B61_CC8A_E9EF_B8B4]);
}

#[test]
fn solid_parts_face_outwards() {
    let at = |[x, y, z]: [f32; 3]| v3(x, y, z);
    for recipe in recipes() {
        for detail in Detail::ALL {
            let prop = build(&recipe, 3, detail);
            // Back faces are culled but for leaves, which are drawn from both sides.
            for part in prop.parts.iter().filter(|p| p.shading != Shading::Foliage) {
                for t in part.indices.chunks_exact(3) {
                    let [a, b, c] = [t[0], t[1], t[2]].map(|i| &part.vertices[i as usize]);
                    let [p, q, r] = [a, b, c].map(|v| at(v.position));
                    let normals = at(a.normal) + at(b.normal) + at(c.normal);
                    let faces = (q - p).cross(r - p).dot(normals);
                    assert!(faces >= 0.0, "{} {detail:?} {:?}: {t:?} faces inwards", recipe.name, part.shading);
                }
            }
        }
    }
}

#[test]
fn a_stand_of_culms_stands_in_its_patch_at_every_detail() {
    let recipe = recipes().remove(2);
    let culms = recipe.plant.as_ref().unwrap().culms.as_ref().unwrap();
    for seed in 1..6 {
        // Where the stems meet the ground, and how wide the stand reaches there.
        let foot = |detail| {
            let prop = build(&recipe, seed, detail);
            let stems = prop.parts.iter().find(|p| p.shading == Shading::Plain).expect("stems");
            let low: Vec<_> = stems.vertices.iter().filter(|v| v.position[1] < 0.02).map(|v| v.position).collect();
            assert!(!low.is_empty(), "stems reach the ground at {detail:?}");
            low.iter().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max)
        };
        let reach = foot(Detail::Full);
        assert!(reach < culms.radius + 0.2, "seed {seed}: {reach}");
        for detail in Detail::ALL {
            assert!((foot(detail) - reach).abs() < 0.12, "seed {seed} {detail:?}");
        }
    }
}

#[test]
fn a_bed_keeps_every_tuft_at_every_detail() {
    let recipe = recipes().remove(3);
    let bed = recipe.plant.as_ref().unwrap().blades.as_ref().unwrap().planted.clone().unwrap();
    for detail in Detail::ALL {
        let prop = build(&recipe, 4, detail);
        let blades = &prop.parts[0];
        // The crossing nearest each blade's foot: every one of them has some.
        let mut found = std::collections::BTreeSet::new();
        for v in blades.vertices.iter().filter(|v| v.position[1] < 0.0) {
            let cell = |x: f32, n: u32, step: f32| (x / step + (n - 1) as f32 * 0.5).round() as i32;
            found.insert((
                cell(v.position[0], bed.rows[0], bed.spacing[0]),
                cell(v.position[2], bed.rows[1], bed.spacing[1]),
            ));
        }
        let inside = found.iter().filter(|(x, z)| (0..5).contains(x) && (0..6).contains(z)).count();
        assert_eq!(inside, 30, "{detail:?}");
    }
}
