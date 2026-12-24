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

/// A boulder and a shrub, as a game writes them.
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
    [rock, tree].map(|t| Recipe::from_json(t).expect("a prop recipe")).to_vec()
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
