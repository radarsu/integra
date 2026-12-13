use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use integra_kernel::math::Vec3;
use integra_kernel::serde_json::{Value, json};
use integra_kernel::{Schema, World};
use integra_terrain::{Land, Recipe};

use super::*;
use crate::{Base, Config, Head, Page};

fn valley() -> Value {
    json!({
        "name": "test valley",
        "size": [64, 64],
        "shape": {
            "base": 2,
            "layers": [ { "name": "hills", "scale": 40, "amplitude": 2, "octaves": 3 } ],
            "edges": { "width": 12, "height": 8 }
        },
        "erosion": { "talus": 1.0, "talus_passes": 0 },
        "water": { "min_area": 1e9, "min_depth": 10, "max_fraction": 0.0 },
        "zones": { "rules": [
            { "name": "rock", "slope": [0.9, 100], "colors": ["#707070"] },
            { "name": "meadow", "colors": ["#60a040"] } ] }
    })
}

static LAND: LazyLock<Land> = LazyLock::new(|| Land::shape(&Recipe::from_value(valley()).unwrap(), 3));

fn setup(extra: Value) -> (Arc<Base>, World) {
    let mut c = json!({
        "voxel": 0.25, "depth": 2.0, "soil_depth": 0.5, "deep": "rock",
        "ground": { "default": "soil", "zones": { "rock": "rock" } },
        "materials": [
            { "name": "soil", "resistance": 0.1, "color": [0.3, 0.2, 0.1], "look": "soil" },
            { "name": "rock", "resistance": 0.5, "color": [0.4, 0.4, 0.4], "look": "rock" },
            { "name": "stone", "resistance": 0.4, "color": [0.6, 0.6, 0.6], "look": "rock" }
        ]
    });
    if let (Value::Object(c), Value::Object(e)) = (&mut c, extra) {
        c.extend(e);
    }
    let zones: Vec<&str> = LAND.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    let base = Arc::new(Base::new(Config::parse(&c, &zones).unwrap(), &LAND));
    let schema = Schema::builder()
        .component::<Page>(integra_kernel::View::Always)
        .component::<Head>(integra_kernel::View::Always)
        .build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });
    (base, world)
}

type P = [u32; 3];

fn key(p: [f32; 3]) -> P {
    p.map(f32::to_bits)
}

/// Every slow column's mesh.
fn meshes(matter: &Matter) -> Vec<Mesh> {
    slow_columns(matter).into_iter().map(|[bx, bz]| column(matter, bx, bz, None)).collect()
}

/// Directed edges of all `meshes` by position, counted, those of the reverse subtracted: what is
/// left is where the surface is open (or wound against its neighbour).
fn open_edges(meshes: &[Mesh]) -> Vec<(P, P)> {
    let mut count: BTreeMap<(P, P), i32> = BTreeMap::new();
    for m in meshes {
        for t in m.indices.as_chunks::<3>().0 {
            for e in 0..3 {
                let (a, b) =
                    (key(m.vertices[t[e] as usize].position), key(m.vertices[t[(e + 1) % 3] as usize].position));
                if a < b {
                    *count.entry((a, b)).or_default() += 1;
                } else {
                    *count.entry((b, a)).or_default() -= 1;
                }
            }
        }
    }
    count.into_iter().filter(|(_, n)| *n != 0).map(|(e, _)| e).collect()
}

/// An open edge is allowed only on the heightfield's edge around the slow columns: both ends on a
/// brick column border next to a column the heightfield draws, exactly at the land's height.
fn assert_closed_but_for_the_land(matter: &Matter, meshes: &[Mesh]) {
    let s = matter.base().voxel_size();
    let e = s * BRICK as f32;
    let slow = slow_columns(matter);
    let on_border = |p: [f32; 3]| {
        let (x, y, z) = (p[0], p[1], p[2]);
        let on = |v: f32| (v / e).round() * e == v;
        let land = (y - matter.base().ground().height_at(x, z)).abs() < 1e-4;
        let near_fast = [-0.01f32, 0.01].iter().any(|&dx| {
            [-0.01f32, 0.01]
                .iter()
                .any(|&dz| !slow.contains(&[((x + dx) / e).floor() as i32, ((z + dz) / e).floor() as i32]))
        });
        (on(x) || on(z)) && land && near_fast
    };
    let open = open_edges(meshes);
    let bad: Vec<_> = open
        .iter()
        .map(|(a, b)| (a.map(f32::from_bits), b.map(f32::from_bits)))
        .filter(|(a, b)| !(on_border(*a) && on_border(*b)))
        .collect();
    assert!(
        bad.is_empty(),
        "{} of {} open edges off the heightfield's edge, e.g. {:?}",
        bad.len(),
        open.len(),
        &bad[..bad.len().min(4)]
    );
}

/// Triangles face out of the matter: just in front of most of the surface is empty, just behind
/// it solid (by area; thin slivers at fill steps aside), and vertex normals agree.
fn assert_outward(matter: &Matter, meshes: &[Mesh]) {
    let (mut good, mut total) = (0.0f32, 0.0f32);
    for m in meshes {
        for t in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].position);
            let n = cross(sub(b, a), sub(c, a));
            let area = length(n) * 0.5;
            if area < 1e-6 {
                continue;
            }
            let n = normalize_or(n, UP);
            let mid = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            let at = |d: f32| Vec3::new(mid[0] + n[0] * d, mid[1] + n[1] * d, mid[2] + n[2] * d);
            let vn = [0, 1, 2].map(|k| m.vertices[t[k] as usize].normal);
            let agree = vn.iter().all(|v| v[0] * n[0] + v[1] * n[1] + v[2] * n[2] > 0.0);
            total += area;
            if !matter.solid_at(at(0.1)) && matter.solid_at(at(-0.1)) && agree {
                good += area;
            }
        }
    }
    assert!(total > 0.0);
    assert!(good / total > 0.95, "only {:.1}% of the surface faces out", 100.0 * good / total);
}

#[test]
fn a_stamped_cut_at_a_brick_boundary_meshes_its_floor() {
    let (x, z) = (-30.0, -30.0);
    let y = LAND.ground.height_at(x, z);
    assert!(y > 8.0, "ground at {y}, expected > 8.0");

    // Depth 10.0 ensures matter is editable down to y - 10.0 (near 0.0), so bedrock is below 4.0.
    // Cut min.y is exactly 4.0, which is the boundary between brick 0 (y: 0..4) and brick 1 (y: 4..8).
    let (base, world) = setup(json!({
        "depth": 10.0,
        "stamps": [
            { "name": "pit", "cut": true, "shape": { "box": { "min": [x - 1.0, 4.0, z - 1.0], "max": [x + 1.0, y + 2.0, z + 1.0] } } }
        ]
    }));
    let matter = Matter::of(&world, base.clone());
    let e = base.voxel_size() * BRICK as f32;
    let bx = (x / e).floor() as i32;
    let bz = (z / e).floor() as i32;
    let m = column(&matter, bx, bz, None);
    assert!(!m.vertices.is_empty(), "cut column must not be empty");
    let floor_verts: Vec<_> = m
        .vertices
        .iter()
        .filter(|v| {
            (v.position[0] - x).abs() < 0.8 && (v.position[2] - z).abs() < 0.8 && (v.position[1] - 4.0).abs() < 0.25
        })
        .collect();
    assert!(!floor_verts.is_empty(), "pit floor at y = 4.0 must produce vertices");
    let ms = meshes(&matter);
    assert_closed_but_for_the_land(&matter, &ms);
    assert_outward(&matter, &ms);
}

#[test]
fn untouched_paving_round_a_crater_stays_paved() {
    // The valley's floor paved as a plaza is: its look blends into the ground's weights as the
    // ground shader reads them (paving negative in the first), not into plain colour.
    let mut recipe = valley();
    recipe["zones"]["rules"][1]["material"] = json!({ "paving": 0.8, "soil": 0.15 });
    let land = Land::shape(&Recipe::from_value(recipe).unwrap(), 3);
    let config = json!({
        "voxel": 0.25, "depth": 2.0, "soil_depth": 0.5, "deep": "rock",
        "ground": { "default": "soil", "zones": { "rock": "rock" } },
        "materials": [
            { "name": "soil", "resistance": 0.1, "color": [0.3, 0.2, 0.1], "look": "soil" },
            { "name": "rock", "resistance": 0.5, "color": [0.4, 0.4, 0.4], "look": "rock" }
        ]
    });
    let zones: Vec<&str> = land.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    let base = Arc::new(Base::new(Config::parse(&config, &zones).unwrap(), &land));
    let schema = Schema::builder()
        .component::<Page>(integra_kernel::View::Always)
        .component::<Head>(integra_kernel::View::Always)
        .build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });

    let (x, z) = (2.0, 2.0);
    let centre = Vec3::new(x, land.ground.height_at(x, z), z);
    Matter::apply(
        &mut world,
        &base,
        &[crate::Op::Carve { shape: crate::Shape::Sphere { center: centre, radius: 0.8 }, strength: 20.0 }],
        1,
    );
    let matter = Matter::of(&world, base.clone());
    let look = GroundLook::new(&land, None, 64);
    let e = base.voxel_size() * BRICK as f32;
    let m = column(&matter, (x / e).floor() as i32, (z / e).floor() as i32, Some(&look));

    // Untouched ground: well away from the crater, on the land's surface.
    let untouched: Vec<_> = m
        .vertices
        .iter()
        .filter(|v| {
            let (dx, dz) = (v.position[0] - x, v.position[2] - z);
            dx * dx + dz * dz > 2.0 * 2.0
                && (v.position[1] - land.ground.height_at(v.position[0], v.position[2])).abs() < 0.1
        })
        .collect();
    assert!(!untouched.is_empty(), "the column holds untouched ground");
    for v in untouched {
        let want = ground_params(look.at(v.position[0], v.position[2]).materials);
        assert!(want[0] < -0.5, "the land there is paved: {want:?}");
        for e in 0..3 {
            assert!(
                (v.params[e] - want[e]).abs() < 0.05,
                "at {:?}: params {:?}, the land's {want:?}",
                v.position,
                v.params
            );
        }
    }
}
