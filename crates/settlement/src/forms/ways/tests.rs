//! Bridges as a builder would make them: a deck comes down onto the bank without a mound raised
//! to meet it, a road coming onto a bridge finds its railing open and its deck at its height, and
//! a pier ending out over the water ends in a jetty head.

use integra_kernel::math::Vec3;
use integra_terrain::Land;
use serde_json::json;

use crate::{Blocks, Planned, Recipe, Role, Settlement, Way, What};

/// A round lake in a cone of land: the ground rises 6 cm a metre from the middle, the water
/// filling it about 30 m out, a low beach all round.
fn lake() -> Land {
    let recipe = integra_terrain::Recipe::from_value(json!({
        "name": "a round lake",
        "size": [160, 160],
        "shape": { "base": 0, "layers": [] },
        "water": { "min_area": 40, "min_depth": 0.5, "max_fraction": 0.11 },
        "zones": {
            "rules": [
                { "name": "lake", "water": true, "colors": ["#305070"] },
                { "name": "sand", "colors": ["#d8c8a0"] },
                { "name": "road", "painted": true, "colors": ["#a08860"] },
                { "name": "plaza", "painted": true, "colors": ["#b0a090"] },
                { "name": "yard", "painted": true, "colors": ["#8a7a5a"] }
            ]
        }
    }))
    .unwrap();
    Land::shape_fitted(&recipe, 1, &|ground, _| {
        for j in 0..ground.heights.nz {
            for i in 0..ground.heights.nx {
                let [x, z] = ground.frame.position(i, j);
                ground.heights.set(i, j, ((x * x + z * z).sqrt() - 30.0) * 0.06);
            }
        }
    }, &|_, _| false)
}

/// A main road across the lake (west to east through the middle), a pier coming onto its
/// bridge from out over the water to the south, and a pier from the southern beach ending out
/// over the water.
fn crossing() -> (Land, Planned) {
    let recipe = Recipe::from_value(json!({
        "name": "a lake crossing",
        "core": { "plaza": 5, "keep": 5 },
        "extent": 70,
        "roads": [
            { "name": "main", "width": 6, "max_grade": 0.15, "bridge_cost": 5, "deck": "plank", "rail": "timber" },
            { "name": "pier", "width": 3.4, "max_grade": 0.3, "bridge_cost": 1.1, "deck": "plank", "rail": "timber", "pier": true }
        ],
        "routes": [
            { "name": "across", "road": "main", "through": [[-70, 0], [70, 0]] },
            { "name": "onto the bridge", "road": "pier", "through": [[0, -20], [0, 0]] },
            { "name": "out over the water", "road": "pier", "through": [[-14, -62], [-14, -16]] }
        ],
        "paint": { "road": "road", "plaza": "plaza", "yard": "yard" },
        "archetypes": [
            { "name": "house", "width": [10, 12], "depth": [10, 12], "floors": [1, 1], "floor_height": 4.6,
              "materials": { "wall": "plaster", "frame": "timber", "roof": "plank", "floor": "plank", "base": "plaster" } }
        ],
        "materials": {
            "plaster": { "color": "#e6dcc8" },
            "timber": { "color": "#5a3b25", "pattern": "planks", "scale": 0.2 },
            "plank": { "color": "#8a6a45", "pattern": "planks", "scale": 0.25 }
        }
    }))
    .unwrap();
    let land = lake();
    let planned = Settlement::plan(&land, &recipe, &Blocks, 1, Some([55.0, 55.0])).unwrap();
    (land, planned)
}

/// The pieces of road `r`'s bridges.
fn bridge(town: &Settlement, r: u32) -> Vec<&crate::Piece> {
    town.buildings.iter().filter(|b| b.what == What::Bridge(r)).flat_map(|b| b.pieces(town)).collect()
}

#[test]
fn a_deck_comes_down_onto_the_bank() {
    let (before, Planned { town, land }) = crossing();
    let level = land.hydrology.lakes[0].level;
    for r in [0, 2] {
        let road = &town.roads[r];
        assert!(road.ways.contains(&Way::Bridge), "road {r} bridges the water");
        let wet = |q: [f32; 3]| land.surface_at(q[0], q[2]).on_water();
        // Where its deck ends on the land, it is on the ground: no step to speak of.
        let mut ends = 0;
        for k in 1..road.ways.len() {
            if (road.ways[k - 1] == Way::Bridge) == (road.ways[k] == Way::Bridge) {
                continue;
            }
            let q = road.points[k];
            assert!(!wet(q), "road {r}: its deck ends over the water at {q:?}");
            let ground = land.ground.height_at(q[0], q[2]);
            assert!(
                (q[1] - ground).abs() <= 0.35,
                "road {r}: its deck ends {} m off the ground at {q:?}",
                q[1] - ground
            );
            ends += 1;
        }
        assert!(ends >= 1, "road {r}: its deck ends on the land");
        // Over the water it stands clear of it.
        for q in road.points.iter().filter(|q| wet(**q)) {
            assert!(q[1] >= level + 0.8, "road {r}: its deck at {q:?} is not clear of the water at {level}");
        }
        // Nothing was heaped up under its way to meet the deck: the ground under every dry point
        // of it is no higher than it was.
        for q in road.points.iter().filter(|q| !wet(**q)) {
            let (was, is) = (before.ground.height_at(q[0], q[2]), land.ground.height_at(q[0], q[2]));
            assert!(is <= was + 0.05, "road {r}: the ground at {q:?} was raised from {was} to {is}");
        }
    }
    // The main road's deck over the dry beach stands on it or on posts.
    let main = &town.roads[0];
    let dry_deck = (0..main.ways.len())
        .filter(|&s| main.ways[s] == Way::Bridge && !land.surface_at(main.points[s][0], main.points[s][2]).on_water());
    assert!(dry_deck.count() >= 2, "the main road's deck runs on over the beach");
}

#[test]
fn a_road_coming_onto_a_bridge_finds_it_open_at_its_height() {
    let (_, Planned { town, .. }) = crossing();
    let (main, pier) = (&town.roads[0], &town.roads[1]);
    // The main road's deck where the pier comes onto it.
    let deck = main.points.iter().min_by(|a, b| a[0].abs().total_cmp(&b[0].abs())).unwrap()[1];
    // The pier's way runs onto the deck at its height: no step, and none of its own deck lies
    // on the main road's at another.
    for q in pier.points.iter().filter(|q| q[2] > -6.0) {
        assert!((q[1] - deck).abs() < 0.05, "the pier at {q:?} meets the deck at {deck}");
    }
    for piece in bridge(&town, 1).iter().filter(|q| q.role == Role::Deck && q.hull.bounds.max.z > -3.0) {
        assert!(
            (piece.hull.bounds.max.y - deck).abs() < 0.05,
            "a deck of the pier's over the main road's: {:?}",
            piece.hull.bounds
        );
    }
    // No railing of the main road's stands across the pier's way; across the bridge from it, it
    // stands unbroken.
    let rails = |z0: f32, z1: f32| {
        bridge(&town, 0)
            .into_iter()
            .filter(|q| q.role == Role::Rail)
            .filter(|q| {
                let b = q.hull.bounds;
                b.max.x > -1.6
                    && b.min.x < 1.6
                    && b.max.z > z0
                    && b.min.z < z1
                    && b.max.y > deck + 0.2
                    && b.min.y < deck + 0.8
            })
            .count()
    };
    assert_eq!(rails(-3.0, -2.8), 0, "the main road's railing is open where the pier comes onto it");
    assert!(rails(2.8, 3.0) > 0, "the main road's railing stands across from the pier");
}

#[test]
fn a_pier_ends_out_over_the_water_in_a_jetty_head() {
    let (_, Planned { town, land }) = crossing();
    let pier = &town.roads[2];
    let end = *pier.points.last().unwrap();
    assert!(land.surface_at(end[0], end[2]).on_water(), "the pier ends over the water");
    assert_eq!(pier.ways.last(), Some(&Way::Bridge));
    let pieces = bridge(&town, 2);
    let inside = |p: Vec3| {
        pieces.iter().any(|q| {
            let b = q.hull.bounds;
            q.role == Role::Rail
                && b.min.x <= p.x
                && p.x <= b.max.x
                && b.min.z <= p.z
                && p.z <= b.max.z
                && b.min.y <= p.y
                && p.y <= b.max.y
        })
    };
    // A railing across its end, either side of the middle (where the ladder comes up).
    for x in [-1.0f32, 1.0] {
        let at = Vec3::new(end[0] + x, end[1] + 0.5, end[2] - 0.1);
        assert!(inside(at), "a railing across the pier's end at {at:?}");
    }
    // A mooring post at a corner, taller than the railing.
    let post = pieces.iter().any(|q| {
        let b = q.hull.bounds;
        q.role == Role::Post
            && b.max.y > end[1] + 1.0
            && (b.min.z - end[2]).abs() < 1.0
            && (b.min.x - end[0]).abs() < 2.5
    });
    assert!(post, "a mooring post at the pier's end");
    // The pier coming onto the main road's bridge ends open: no railing across its end there.
    let joined = town.roads[1].points.last().copied().unwrap();
    let across = bridge(&town, 1).into_iter().any(|q| {
        let b = q.hull.bounds;
        q.role == Role::Rail
            && b.min.z <= joined[2] + 0.3
            && b.max.z >= joined[2] - 0.3
            && b.min.x < joined[0]
            && b.max.x > joined[0]
    });
    assert!(!across, "no railing across the pier's end where it comes onto the bridge");
}
