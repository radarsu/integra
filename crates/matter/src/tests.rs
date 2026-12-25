use std::sync::{Arc, LazyLock};

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::serde_json::{Value, json};
use integra_kernel::{Schema, World};
use integra_terrain::{Land, Recipe};

use super::*;
use crate::query::Under;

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

fn config(extra: Value) -> Config {
    let mut c = json!({
        "voxel": 0.25, "depth": 2.0, "soil_depth": 0.5, "deep": "rock",
        "ground": { "default": "soil", "zones": { "rock": "rock" } },
        "materials": [
            { "name": "soil", "resistance": 0.1, "color": [0.3, 0.2, 0.1], "dust": 0.5 },
            { "name": "rock", "resistance": 0.5, "color": [0.4, 0.4, 0.4], "debris": 0.3 },
            { "name": "stone", "resistance": 0.4, "color": [0.6, 0.6, 0.6] }
        ]
    });
    if let (Value::Object(c), Value::Object(e)) = (&mut c, extra) {
        c.extend(e);
    }
    let zones: Vec<&str> = LAND.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    Config::parse(&c, &zones).unwrap()
}

fn world(base: &Base) -> World {
    let schema = Schema::builder()
        .component::<Page>(integra_kernel::View::Always)
        .component::<Head>(integra_kernel::View::Always)
        .build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });
    world
}

fn setup(extra: Value) -> (Arc<Base>, World) {
    let base = Arc::new(Base::new(config(extra), &LAND));
    let world = world(&base);
    (base, world)
}

fn ground(x: f32, z: f32) -> f32 {
    LAND.ground.height_at(x, z)
}

#[test]
fn capsule_stamp_keeps_its_top_inside_the_voxel_midpoint() {
    let (base, _) = setup(json!({ "stamps": [
        { "name": "beam", "material": "stone", "shape": {
            "capsule": { "a": [-1.0, 8.0, 0.125], "b": [1.0, 8.0, 0.125], "radius": 0.125 }
        } }
    ] }));
    let shape = base.config.stamps[0].shape;
    let (bottom, top) = shape.interval(0.125, 0.125, 1.0).unwrap();
    assert_eq!(bottom, 7.875f32.next_up());
    assert_eq!(top, 8.125f32.next_down());
    assert_eq!(base.brick([0, 2, 0])[index(0, 0, 0)], voxel(3, 7));
}

#[test]
fn identical_edited_bricks_at_different_positions_are_carved_independently() {
    use integra_kernel::content;

    let (base, mut world) = setup(json!({}));
    let by = (base.extent.max[1] - 1).div_euclid(BRICK) - 1;
    let bricks = [[0i32, by, 0], [1, by, 0]];
    let solid = voxel(1, FULL);
    let hash = content::put(&[], vec![solid; BRICK_VOXELS]);
    let mut bytes = Vec::new();
    for c in bricks {
        for axis in c {
            bytes.extend_from_slice(&axis.to_le_bytes());
        }
        bytes.extend_from_slice(&0u64.to_le_bytes());
    }
    let page = content::put(&[hash, hash], bytes);
    let entity = world.spawn();
    world.insert(entity, Page { x: 0, z: 0, hash: page, bricks: 2, _pad: 0 });

    let y = (by * BRICK) as f32 * base.voxel_size() + 2.0;
    let shape = Shape::Sphere { center: Vec3::new(3.75, y, 2.0), radius: 2.5 };
    Matter::apply(&mut world, &base, &[Op::Carve { shape, strength: 20.0 }], 1);
    let matter = Matter::of(&world, base);
    // The same local voxel is inside the sphere in the first brick, outside in the second.
    let at = index(14, 8, 8);
    assert_eq!(matter.brick(bricks[0])[at], 0, "inside the carve");
    assert_eq!(matter.brick(bricks[1])[at], solid, "outside the carve must remain solid");
}

/// `Matter::blocks_line` as it was first written (every step looks its column up afresh): the
/// faster one must answer every line the same.
fn blocks_line_reference(matter: &Matter, from: Vec3, to: Vec3, margin: f32) -> bool {
    let delta = to - from;
    let length = delta.length();
    if length <= 2.0 * margin {
        return false;
    }
    let s = matter.base().voxel_size();
    let e = s * BRICK as f32;
    let dir = delta * (1.0 / length);
    let (mut t, end) = (margin, length - margin);
    while t < end {
        let p = from + dir * t;
        let (bx, bz) = ((p.x / e).floor() as i32, (p.z / e).floor() as i32);
        if !(matter.base().is_stamped(bx, bz) || !matter.edited_column(bx, bz).is_empty()) {
            let exit = |pos: f32, d: f32, cell: i32| -> f32 {
                if d > 1e-6 {
                    ((cell + 1) as f32 * e - pos) / d
                } else if d < -1e-6 {
                    (cell as f32 * e - pos) / d
                } else {
                    f32::INFINITY
                }
            };
            let (ex, ez) = (exit(p.x, dir.x, bx), exit(p.z, dir.z, bz));
            let skip = if ex < ez { ex } else { ez };
            t += if skip > 1e-4 { skip + 1e-4 } else { s * 0.75 };
            continue;
        }
        if matter.column_at(p.x, p.z).solid_at(p.y) {
            return true;
        }
        t += s * 0.75;
    }
    false
}

#[test]
fn sight_lines_keep_the_sample_phase_when_grouping_air_above_columns() {
    for size in [0.125, 0.25, 0.3, 0.7] {
        let (base, world) = setup(json!({ "voxel": size, "stamps": [
            { "name": "wall", "material": "stone", "shape": { "box": { "min": [-12, 0, -3], "max": [12, 4, -2.2] } } }
        ] }));
        let matter = Matter::of(&world, base);
        let check = |a, b| {
            for margin in [0.0, 0.1, 1.0] {
                assert_eq!(
                    matter.blocks_line(a, b, margin),
                    blocks_line_reference(&matter, a, b, margin),
                    "voxel {size}, margin {margin}: {a:?} → {b:?}"
                );
            }
        };
        let e = size * BRICK as f32;
        for bx in -2..=2 {
            for bz in -2..=2 {
                let mut ceiling = matter.base().ground_ceiling(bx, bz);
                if let Some((by, _)) = matter.base().stamped(bx, bz).last() {
                    ceiling = ceiling.max(((by + 1) * BRICK) as f32 * size);
                }
                let top = ceiling + size;
                let edge = bx as f32 * e;
                for x in [edge.next_down(), edge, edge.next_up()] {
                    for y in [top.next_down(), top, top.next_up(), top + 10.0] {
                        let a = Vec3::new(x, y, bz as f32 * e);
                        for d in [Vec3::new(e * 2.0, -10.0, -e), Vec3::new(1e-7, -30.0, -1e-7), Vec3::new(-e, 0.0, e)] {
                            check(a, a + d);
                            check(a + d, a);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_pit_cut_to_the_edge_of_what_was_dug_is_walled_by_the_land_beyond() {
    // One brick column (4 m) dug out to its edges: the columns round it are the land's own.
    let (base, mut world) = setup(json!({}));
    let (x0, z0) = (4.0, 4.0);
    let h = ground(x0 + 2.0, z0 + 2.0);
    let pit =
        Shape::Box { min: Vec3::new(x0 + 0.01, h - 1.5, z0 + 0.01), max: Vec3::new(x0 + 3.99, h + 5.0, z0 + 3.99) };
    Matter::apply(&mut world, &base, &[Op::Carve { shape: pit, strength: 20.0 }], 1);
    let matter = Matter::of(&world, base.clone());
    let s = base.voxel_size();
    let (i, k) = ((x0 / s) as i32, (z0 / s) as i32);
    assert!(matter.slow(i, k) && !matter.slow(i - 1, k), "only the pit's brick column is dug");
    let floor = matter.floor_under(x0 + 2.0, z0 + 2.0, h).unwrap();
    // A body down in the pit against its west side: the land's side is a wall too.
    let region = Aabb::from_center(Vec3::new(x0 + 0.5, floor + 0.9, z0 + 2.0), Vec3::new(0.9, 0.9, 0.9));
    let west = |walls: &[Aabb]| walls.iter().any(|w| w.max.x <= x0 + 1e-4 && w.max.y > floor + 1.0);
    assert!(!west(&matter.walls(&region, floor + 0.5, |_, _| floor + 0.5)), "the land is no slow column");
    let walls = matter.walls_with_land(&region, floor + 0.5, |_, _| floor + 0.5);
    assert!(west(&walls), "but with the land it is a wall: {walls:?}");
    // Nowhere near anything dug, there are none.
    let far = Aabb::from_center(Vec3::new(-10.0, ground(-10.0, 4.0), 4.0), Vec3::ONE);
    assert!(matter.walls_with_land(&far, f32::NEG_INFINITY, |_, _| f32::NEG_INFINITY).is_empty());
}

#[test]
fn the_floors_of_columns_are_each_column_s_own_and_none_rises_where_none_is_said_to() {
    // A pit, a heap and a tunnel: every column's floor under a reference is what the column read
    // by itself says, a wall where the reference is in its matter; and wherever a column's floor
    // is over a height, the region it is in is said to rise over it.
    let (base, mut world) = setup(json!({}));
    let h = ground(6.0, 6.0);
    let pit = Shape::Box { min: Vec3::new(4.5, h - 1.0, 4.5), max: Vec3::new(7.5, h + 5.0, 7.5) };
    let heap = Shape::Sphere { center: Vec3::new(9.0, ground(9.0, 6.0) + 0.3, 6.0), radius: 0.9 };
    let tunnel = Shape::Box { min: Vec3::new(1.0, h - 1.6, 5.0), max: Vec3::new(4.0, h - 0.6, 7.0) };
    let ops = [
        Op::Carve { shape: pit, strength: 20.0 },
        Op::Fill { shape: heap, material: 2 },
        Op::Carve { shape: tunnel, strength: 20.0 },
    ];
    Matter::apply(&mut world, &base, &ops, 1);
    let matter = Matter::of(&world, base.clone());
    let s = base.voxel_size();
    let (i, k) = ([(0.0 / s) as i32, (12.0 / s) as i32], [(3.0 / s) as i32, (9.0 / s) as i32]);
    let (mut floors, mut walls, mut read) = (Vec::new(), 0, 0);
    for reference in [h - 1.2, h - 0.4, h + 0.3, h + 2.0, f32::INFINITY] {
        matter.floors(i, k, reference, &mut floors);
        assert_eq!(floors.len(), ((i[1] - i[0] + 1) * (k[1] - k[0] + 1)) as usize);
        let mut each = floors.iter();
        for kk in k[0]..=k[1] {
            for ii in i[0]..=i[1] {
                let floor = *each.next().unwrap();
                match matter.column(ii, kk).under(reference) {
                    query::Under::Floor(top) => assert_eq!(floor.to_bits(), top.to_bits(), "({ii}, {kk}) under {reference}"),
                    query::Under::Inside(_) => {
                        assert_eq!(floor, f32::INFINITY, "({ii}, {kk}) under {reference}");
                        walls += 1;
                    }
                }
                read += 1;
                if floor.is_finite() {
                    let column = Aabb {
                        min: Vec3::new(ii as f32 * s + 0.01, 0.0, kk as f32 * s + 0.01),
                        max: Vec3::new(ii as f32 * s + 0.02, 0.0, kk as f32 * s + 0.02),
                    };
                    assert!(matter.tops_over(&column, floor - 0.01), "({ii}, {kk}) is topped at {floor}");
                }
            }
        }
    }
    assert!(walls > 100 && walls < read / 2, "floors and walls both: {walls} of {read}");
    // Nothing rises over a height well above everything there.
    let all = Aabb { min: Vec3::new(0.0, 0.0, 3.0), max: Vec3::new(12.0, 0.0, 9.0) };
    assert!(!matter.tops_over(&all, h + 30.0));
}

#[test]
fn a_slab_stands_along_its_line_any_way_round() {
    // A ramp along the diagonal, 2 m either side of it, from 0 up to 1 m at `a` and 5 m at `b`.
    let slab = Shape::Slab { a: Vec3::new(0.0, 1.0, 0.0), b: Vec3::new(10.0, 5.0, 10.0), radius: 2.0, bottom: 0.0 };
    assert!(slab.check().is_ok());
    let (bottom, top) = slab.interval(5.0, 5.0, 1.0).expect("on its line");
    assert_eq!(bottom, 0.0);
    assert!((top - 3.0).abs() < 1e-5, "halfway up the ramp: {top}");
    assert!(slab.interval(6.0, 4.0, 1.0).is_some(), "1.4 m across the line is in it");
    assert!(slab.interval(7.0, 3.0, 1.0).is_none(), "2.8 m across the line is not");
    // Round ends keep their end's height.
    let (_, end) = slab.interval(-1.0, -1.0, 1.0).expect("in the round end");
    assert_eq!(end, 1.0);
    let bounds = slab.bounds();
    assert_eq!((bounds.min.y, bounds.max.y), (0.0, 5.0));
    // Its top lower than its bottom is no slab.
    assert!(Shape::Slab { a: Vec3::ZERO, b: Vec3::ONE, radius: 1.0, bottom: 0.5 }.check().is_err());
}

#[test]
fn a_column_read_at_once_reads_as_voxel_by_voxel() {
    for size in [0.25, 0.3, 0.7] {
        let (base, mut world) = setup(json!({ "voxel": size, "stamps": [
            { "name": "wall", "material": "stone", "shape": { "box": { "min": [-6, 0, -3], "max": [6, 4, -2.2] } } },
            { "name": "pit", "cut": true, "shape": { "box": { "min": [2, -1, 2], "max": [5, 9, 5] } } }
        ] }));
        let crater = Shape::Sphere { center: Vec3::new(-4.0, ground(-4.0, 3.0), 3.0), radius: 2.5 };
        Matter::apply(&mut world, &base, &[Op::Carve { shape: crater, strength: 20.0 }], 1);
        let matter = Matter::of(&world, base.clone());
        assert!(matter.is_edited());
        let (bottom, top) = (base.extent.min[1] - 3, base.extent.max[1] + 3);
        let reach = (8.0 / size) as i32;
        for i in (-reach..reach).step_by(3) {
            for k in (-reach..reach).step_by(3) {
                let column = matter.column(i, k);
                for j0 in (bottom..top).step_by(7) {
                    for len in [1, 13, (top - j0) as usize] {
                        let mut out = vec![0xaa; len];
                        column.voxels(j0, &mut out);
                        let each: Vec<u8> = (j0..).take(len).map(|j| column.voxel(j)).collect();
                        assert_eq!(out, each, "voxel {size}, column ({i}, {k}), from {j0}");
                    }
                }
            }
        }
    }
}

#[test]
fn sight_lines_through_dug_and_stamped_bricks_answer_as_every_sample_tested() {
    // Walls and a tower stamped, craters and tunnels dug through them and the ground: bricks with
    // cells of air beside cells of matter, which a line strides past.
    let (base, mut world) = setup(json!({ "stamps": [
        { "name": "wall", "material": "stone", "shape": { "box": { "min": [-12, 0, -3], "max": [12, 4, -2.2] } } },
        { "name": "tower", "material": "stone", "shape": { "box": { "min": [5, 0, 5], "max": [7.3, 9, 6.1] } } }
    ] }));
    let mut rng = integra_kernel::Random::seeded(11);
    let mut ops = Vec::new();
    for _ in 0..14 {
        let (x, z) = (rng.range(-14.0, 14.0), rng.range(-14.0, 14.0));
        let center = Vec3::new(x, ground(x, z) + rng.range(-1.0, 2.5), z);
        ops.push(Op::Carve { shape: Shape::Sphere { center, radius: rng.range(0.6, 2.4) }, strength: 20.0 });
    }
    ops.push(Op::Carve {
        shape: Shape::Box { min: Vec3::new(-10.0, 0.5, -3.5), max: Vec3::new(10.0, 2.0, -1.5) },
        strength: 20.0,
    });
    Matter::apply(&mut world, &base, &ops, 1);
    let matter = Matter::of(&world, base);
    assert!(matter.is_edited());
    let point = |rng: &mut integra_kernel::Random| {
        let (x, z) = (rng.range(-16.0, 16.0), rng.range(-16.0, 16.0));
        Vec3::new(x, ground(x, z) + rng.range(-1.5, 6.0), z)
    };
    let mut blocked = 0;
    for k in 0..6000 {
        let a = point(&mut rng);
        let b = match k % 3 {
            0 => Vec3::new(a.x + rng.range(-20.0, 20.0), a.y, a.z),
            1 => Vec3::new(a.x, a.y + rng.range(-6.0, 6.0), a.z + rng.range(-0.01, 0.01)),
            _ => point(&mut rng),
        };
        for margin in [0.0, 1.0] {
            let fast = matter.blocks_line(a, b, margin);
            assert_eq!(fast, blocks_line_reference(&matter, a, b, margin), "margin {margin}: {a:?} → {b:?}");
            blocked += fast as usize;
        }
    }
    assert!(blocked > 1000 && blocked < 11000, "lines both blocked and clear: {blocked}");
}

/// [`Matter::floor_under`] with every column read voxel by voxel ([`Column::under`]): what it
/// was before what tops a column was kept.
fn floor_under_reference(matter: &Matter, x: f32, z: f32, reference: f32) -> Option<f32> {
    use crate::base::floor;
    use crate::query::Under;

    let s = matter.base().voxel_size();
    let (fx, fz) = (x / s - 0.5, z / s - 0.5);
    let (i0, k0) = (floor(fx), floor(fz));
    let (tx, tz) = (fx - i0 as f32, fz - k0 as f32);
    let corners = [
        (i0, k0, (1.0 - tx) * (1.0 - tz)),
        (i0 + 1, k0, tx * (1.0 - tz)),
        (i0, k0 + 1, (1.0 - tx) * tz),
        (i0 + 1, k0 + 1, tx * tz),
    ];
    if !corners.iter().any(|&(i, k, _)| matter.slow(i, k)) {
        return None;
    }
    let (mut sum, mut weight) = (0.0f32, 0.0f32);
    let mut inside: Option<f32> = None;
    for &(i, k, w) in &corners {
        match matter.column(i, k).under(reference) {
            Under::Floor(top) => {
                sum += top * w;
                weight += w;
            }
            Under::Inside(top) => {
                inside = Some(inside.map_or(top, |t: f32| if top < t { top } else { t }));
            }
        }
    }
    if weight > 1e-6 { Some(sum / weight) } else { inside }
}

#[test]
fn the_floor_from_what_tops_a_column_is_the_floor_read_voxel_by_voxel() {
    // Walls, a pit and a roof on posts stamped, craters and a tunnel dug: floors asked for from
    // over everything, from on the ground, from inside it, from under overhangs and from tunnels.
    for size in [0.25, 0.3, 0.7] {
        let (base, mut world) = setup(json!({ "voxel": size, "stamps": [
            { "name": "wall", "material": "stone", "shape": { "box": { "min": [-12, 0, -3], "max": [12, 4, -2.2] } } },
            { "name": "roof", "material": "stone", "shape": { "box": { "min": [-9, 5, 4], "max": [-3, 5.6, 9] } } },
            { "name": "pit", "cut": true, "shape": { "box": { "min": [2, -1, 2], "max": [5, 9, 5] } } }
        ] }));
        let mut rng = integra_kernel::Random::seeded(5);
        let point = |rng: &mut integra_kernel::Random| (rng.range(-15.0, 15.0), rng.range(-15.0, 15.0));
        let mut asked = [0usize; 3];
        // Before anything is dug (the base's own tops), then dug twice (each page's own).
        for round in 0..3 {
            if round > 0 {
                let mut ops = Vec::new();
                for _ in 0..8 {
                    let (x, z) = point(&mut rng);
                    let center = Vec3::new(x, ground(x, z) + rng.range(-1.0, 2.5), z);
                    ops.push(Op::Carve { shape: Shape::Sphere { center, radius: rng.range(0.6, 2.4) }, strength: 20.0 });
                }
                ops.push(Op::Carve {
                    shape: Shape::Box { min: Vec3::new(-10.0, 0.5, -3.5), max: Vec3::new(10.0, 2.0, -1.5) },
                    strength: 20.0,
                });
                let (x, z) = point(&mut rng);
                let heap = Shape::Sphere { center: Vec3::new(x, ground(x, z) + 0.5, z), radius: 1.5 };
                ops.push(Op::Fill { shape: heap, material: 2 });
                Matter::apply(&mut world, &base, &ops, round);
            }
            let matter = Matter::of(&world, base.clone());
            assert_eq!(matter.is_edited(), round > 0);
            // Twice over the same points: as each column's top is first read, and as it is kept.
            let from = rng;
            for pass in 0..2 {
                rng = from;
                for n in 0..20_000 {
                    let (x, z) = point(&mut rng);
                    let reference = match n % 5 {
                        0 => f32::INFINITY,
                        1 => ground(x, z) - rng.range(4.0, 40.0),
                        2 => ground(x, z) + rng.range(-0.05, 0.05),
                        _ => ground(x, z) + rng.range(-4.0, 8.0),
                    };
                    let fast = matter.floor_under(x, z, reference);
                    let slow = floor_under_reference(&matter, x, z, reference);
                    assert_eq!(
                        fast.map(f32::to_bits),
                        slow.map(f32::to_bits),
                        "voxel {size}, round {round}, pass {pass}: ({x}, {z}) under {reference}: {fast:?} {slow:?}"
                    );
                    asked[fast.map_or(0, |f| if f > ground(x, z) + 0.1 { 1 } else { 2 })] += 1;
                }
            }
        }
        assert!(asked.iter().all(|&n| n > 2000), "the land's own, floors over it and under it: {asked:?}");
    }
}

#[test]
fn walls_over_a_limit_are_the_runs_of_every_column_read() {
    // `Matter::walls` leaves out the columns that what tops them says are no higher than the
    // limit: the boxes are those of every column's runs, read.
    let (base, mut world) = setup(json!({ "stamps": [
        { "name": "wall", "material": "stone", "shape": { "box": { "min": [-12, 0, -3], "max": [12, 4, -2.2] } } },
        { "name": "roof", "material": "stone", "shape": { "box": { "min": [-9, 5, 4], "max": [-3, 5.6, 9] } } }
    ] }));
    let mut rng = integra_kernel::Random::seeded(9);
    let mut ops = Vec::new();
    for _ in 0..10 {
        let (x, z) = (rng.range(-14.0, 14.0), rng.range(-14.0, 14.0));
        let center = Vec3::new(x, ground(x, z) + rng.range(-1.0, 2.5), z);
        ops.push(Op::Carve { shape: Shape::Sphere { center, radius: rng.range(0.6, 2.4) }, strength: 20.0 });
    }
    Matter::apply(&mut world, &base, &ops, 1);
    let matter = Matter::of(&world, base.clone());
    let s = base.voxel_size();
    let (mut walled, mut open) = (0, 0);
    for n in 0..4000 {
        let (x, z) = (rng.range(-15.0, 15.0), rng.range(-15.0, 15.0));
        let feet = ground(x, z) + rng.range(-2.0, 6.0);
        let region = Aabb::from_center(Vec3::new(x, feet + 0.9, z), Vec3::new(0.7, 0.9 + rng.range(0.0, 1.0), 0.7));
        let limit = |cx: f32, cz: f32| feet + 0.3 + ((cx - x).abs() + (cz - z).abs()) * 0.5;
        let land = n % 2 == 0;
        // The least any limit is, most times; nothing said of it, or what is no number, the others.
        let least = [feet + 0.3, feet + 0.3, feet + 0.3, f32::NEG_INFINITY, f32::NAN][n / 2 % 5];
        let walls =
            if land { matter.walls_with_land(&region, least, limit) } else { matter.walls(&region, least, limit) };
        // Every column's runs over the limit, one box each, as `walls` merges them along x.
        let mut expected: Vec<Aabb> = Vec::new();
        if matter.slow_within(&region) {
            let floor = crate::base::floor;
            for k in floor(region.min.z / s)..=floor(region.max.z / s) {
                for i in floor(region.min.x / s)..=floor(region.max.x / s) {
                    let column = matter.column(i, k);
                    if !(land || column.slow) {
                        continue;
                    }
                    let above = limit((i as f32 + 0.5) * s, (k as f32 + 0.5) * s);
                    let mut runs = Vec::new();
                    column.runs(region.min.y, region.max.y, &mut runs);
                    for (bottom, top) in runs {
                        if top <= above + 1e-4 || top < region.min.y || bottom > region.max.y {
                            continue;
                        }
                        let x0 = i as f32 * s;
                        let joined = expected.iter_mut().find(|b| {
                            b.max.x == x0
                                && b.min.z == k as f32 * s
                                && (b.min.y - bottom).abs() < 1e-4
                                && (b.max.y - top).abs() < 1e-4
                        });
                        match joined {
                            Some(b) => b.max.x = x0 + s,
                            None => expected.push(Aabb {
                                min: Vec3::new(x0, bottom, k as f32 * s),
                                max: Vec3::new(x0 + s, top, (k + 1) as f32 * s),
                            }),
                        }
                    }
                }
            }
        }
        let bits = |boxes: &[Aabb]| {
            let mut all: Vec<[u32; 6]> = boxes
                .iter()
                .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f32::to_bits))
                .collect();
            all.sort_unstable();
            all
        };
        assert_eq!(bits(&walls), bits(&expected), "region {region:?}, land {land}");
        if walls.is_empty() { open += 1 } else { walled += 1 }
    }
    assert!(walled > 500 && open > 500, "regions with walls and without: {walled} {open}");
}

/// A voxel is filled from its bottom, so a tunnel whose roof falls part way up a voxel cannot
/// keep that voxel's upper part as such: the carve rounds the roof to a voxel boundary, and never
/// leaves the part over it shifted down as a sheet of matter floating inside the tunnel.
#[test]
fn a_tunnel_roof_part_way_up_a_voxel_leaves_no_floating_sheet() {
    let s = 0.25;
    // Roofs 0.09 and 0.17 m up a voxel: the first keeps that voxel whole (less is carved of it than
    // is left), the second carves it out.
    for (n, part) in [0.09f32, 0.17].into_iter().enumerate() {
        let (base, mut world) = setup(json!({}));
        let (x0, z0) = (20.0 + 4.0 * n as f32, 30.0);
        let mut least = f32::INFINITY;
        for i in 0..=8 {
            for k in 0..=8 {
                least = least.min(ground(x0 + i as f32 * 0.25, z0 + k as f32 * 0.25));
            }
        }
        let high = ((least - 0.5) / s).floor() * s + part;
        let low = high - 0.6;
        let shape = Shape::Box { min: Vec3::new(x0, low, z0), max: Vec3::new(x0 + 2.0, high, z0 + 2.0) };
        Matter::apply(&mut world, &base, &[Op::Carve { shape, strength: 20.0 }], 1);
        let matter = Matter::of(&world, base);
        for i in 2..6 {
            for k in 2..6 {
                let (x, z) = (x0 + (i as f32 + 0.5) * s, z0 + (k as f32 + 0.5) * s);
                let middle = (low + high) * 0.5;
                assert!(!matter.solid_at(Vec3::new(x, middle, z)), "the tunnel is dug at ({x}, {z})");
                // In the tunnel's upper half, solid is only the roof hanging from above: no air over it.
                let mut ceiling = None;
                let mut y = middle;
                while y < high - 0.02 {
                    let solid = matter.solid_at(Vec3::new(x, y, z));
                    match ceiling {
                        None if solid => ceiling = Some(y),
                        Some(c) => assert!(solid, "air at {y} over matter from {c} in the tunnel at ({x}, {z})"),
                        None => {}
                    }
                    y += 0.005;
                }
                let boundary = (high / s).round() * s;
                match ceiling {
                    Some(roof) => assert!((roof - boundary).abs() < 0.03, "the roof at {roof} is on the voxel boundary {boundary}"),
                    None => assert!(boundary > high, "the roof voxel at {boundary} is carved out"),
                }
                assert!(!matter.solid_at(Vec3::new(x, boundary - 0.01, z)), "the tunnel reaches its roof");
                assert!(matter.solid_at(Vec3::new(x, boundary + 0.01, z)), "matter over the tunnel stays");
            }
        }
    }
}

#[test]
fn packed_earth_carries_its_wear_to_the_ground_shader() {
    // Packed earth is a negative soil weight, taken beyond -1 by how worn it is.
    let c = config(json!({ "materials": [
        { "name": "soil", "resistance": 0.1, "color": [0.3, 0.2, 0.1], "look": "soil" },
        { "name": "rock", "resistance": 0.5, "color": [0.4, 0.4, 0.4], "look": "rock" },
        { "name": "yard", "resistance": 1.0, "color": [0.25, 0.21, 0.16], "look": "earth" },
        { "name": "way", "resistance": 1.0, "color": [0.18, 0.15, 0.11], "look": "earth", "wear": 0.75 }
    ] }));
    let weights = |name: &str| {
        let m = &c.materials[usize::from(c.material(name).unwrap())];
        m.look.weights(m.wear)
    };
    assert_eq!(weights("soil"), [0.0, 1.0, 0.0]);
    assert_eq!(weights("yard"), [0.0, -1.0, 0.0]);
    assert_eq!(weights("way"), [0.0, -1.75, 0.0]);
    // Only packed earth is worn.
    let zones: Vec<&str> = LAND.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    let worn_soil = json!({
        "voxel": 0.25, "depth": 2.0, "deep": "soil", "ground": { "default": "soil" },
        "materials": [ { "name": "soil", "resistance": 0.1, "color": [0.3, 0.2, 0.1], "look": "soil", "wear": 0.5 } ]
    });
    assert!(Config::parse(&worn_soil, &zones).unwrap_err().contains("wear"));
}

/// Ops carried out together build on each other as one after another would: a second dig in a
/// brick the first has dug keeps the first's hole.
#[test]
fn ops_carried_out_together_leave_what_they_do_one_after_another() {
    let (x, z) = (20.25, 30.25);
    let dig = |dx: f32| {
        let g = ground(x + dx + 0.25, z + 0.25);
        let shape = Shape::Box { min: Vec3::new(x + dx, g - 1.0, z), max: Vec3::new(x + dx + 0.5, g + 0.5, z + 0.5) };
        (Op::Carve { shape, strength: 20.0 }, Vec3::new(x + dx + 0.25, g - 0.5, z + 0.25))
    };
    let [(first, a), (second, b)] = [dig(0.0), dig(1.0)];
    let (base, mut together) = setup(json!({}));
    let done = Matter::apply(&mut together, &base, &[first, second], 1);
    let mut apart = world(&base);
    Matter::apply(&mut apart, &base, &[first], 1);
    Matter::apply(&mut apart, &base, &[second], 1);
    let (together, apart) = (Matter::of(&together, base.clone()), Matter::of(&apart, base.clone()));
    assert!(!done.changed.is_empty());
    for &c in &done.changed {
        assert_eq!(together.brick(c), apart.brick(c), "brick {c:?}");
    }
    assert!(!together.solid_at(a) && !together.solid_at(b), "both holes dug");
}

/// A fill over the ground tops its part-filled voxels up with the matter they already hold; only
/// voxels that were empty take the fill's.
#[test]
fn a_fill_tops_a_part_filled_voxel_up_with_its_own_matter() {
    let (base, mut world) = setup(json!({}));
    let s = base.voxel_size();
    let stone = base.config.material("stone").unwrap();
    let (x0, z0) = (20.0, 30.0);
    let (i0, k0) = ((x0 / s) as i32, (z0 / s) as i32);
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..=8 {
        for k in 0..=8 {
            let g = ground(x0 + i as f32 * s, z0 + k as f32 * s);
            (low, high) = (low.min(g - 0.5), high.max(g + 1.0));
        }
    }
    let before = Matter::of(&world, base.clone());
    let heap = Shape::Box { min: Vec3::new(x0, low, z0), max: Vec3::new(x0 + 8.0 * s, high, z0 + 8.0 * s) };
    Matter::apply(&mut world, &base, &[Op::Fill { shape: heap, material: stone }], 1);
    let after = Matter::of(&world, base.clone());
    // Every voxel the heap covers whole.
    let (j0, j1) = ((low / s).ceil() as i32, (high / s).floor() as i32);
    let mut topped = 0;
    for i in i0..i0 + 8 {
        for k in k0..k0 + 8 {
            for j in j0..j1 {
                let (was, is) = (before.column(i, k).voxel(j), after.column(i, k).voxel(j));
                assert_eq!(fill(is), FULL, "({i}, {j}, {k}) is filled");
                let own = if fill(was) > 0 { material(was) } else { stone };
                assert_eq!(material(is), own, "({i}, {j}, {k}) was {was}");
                topped += usize::from(fill(was) > 0 && fill(was) < FULL);
            }
        }
    }
    assert!(topped > 10, "part-filled voxels topped up: {topped}");
}

/// Healing goes round the edited bricks: each gets its step before any gets a second.
#[test]
fn healing_comes_to_every_brick_before_it_comes_to_one_again() {
    let (base, mut world) = setup(json!({}));
    let dig = |x: f32, z: f32| Op::Carve {
        shape: Shape::Sphere { center: Vec3::new(x, ground(x, z), z), radius: 1.5 },
        strength: 20.0,
    };
    let ops: Vec<Op> = [-20.0, -9.0, 2.0, 13.0, 24.0].into_iter().flat_map(|x| [dig(x, -7.0), dig(-x, 9.0)]).collect();
    Matter::apply(&mut world, &base, &ops, 1);
    let mut due: Vec<[i32; 3]> = Matter::of(&world, base.clone()).edited().map(|(c, _)| c).collect();
    let budget = 3;
    let mut healed: Vec<[i32; 3]> =
        (0..due.len().div_ceil(budget)).flat_map(|_| heal(&mut world, &base, 100, 10, 1, budget, |_| false)).collect();
    healed.truncate(due.len());
    due.sort_unstable();
    healed.sort_unstable();
    assert_eq!(healed, due);
}

/// A column read from far under the map, or to far over it, answers at once and as from its ends.
#[test]
fn a_column_is_read_from_as_far_off_as_one_likes() {
    let (base, world) = setup(json!({ "stamps": [
        { "name": "wall", "material": "stone", "shape": { "box": { "min": [1, 0, 1], "max": [3, 9, 3] } } }
    ] }));
    let matter = Matter::of(&world, base.clone());
    let low = base.extent.min[1] as f32 * base.voxel_size();
    for (x, z) in [(2.0, 2.0), (-7.0, 5.0)] {
        let column = matter.column_at(x, z);
        let top = |y: f32| match column.under(y) {
            Under::Floor(top) | Under::Inside(top) => top,
        };
        let runs = |y0: f32, y1: f32| {
            let mut out = Vec::new();
            column.runs(y0, y1, &mut out);
            out
        };
        let near = runs(low - 1.0, 30.0);
        for far in [1e4, 1e9, f32::MAX] {
            assert_eq!(top(-far), top(low - 1.0));
            assert_eq!(top(far), top(30.0));
            let deep = runs(-far, far);
            assert_eq!(deep.len(), near.len());
            assert_eq!(deep[0].1, near[0].1);
            assert!(deep[0].0 <= low && runs(-far, -far / 2.0).len() == 1 && runs(far / 2.0, far).is_empty());
        }
    }
}

/// Stamps reach every corner of the map, bricks that lie partly off it among them.
#[test]
fn a_stamp_at_any_corner_of_the_map_is_in_its_matter() {
    let post = |x: f32, z: f32| {
        json!({ "name": "post", "material": "stone", "shape": { "box": { "min": [x - 1.0, 0, z - 1.0], "max": [x + 1.0, 19, z + 1.0] } } })
    };
    let corners = [(-31.0, -31.0), (-31.0, 31.0), (31.0, -31.0), (31.0, 31.0)];
    // Bricks of 4.8 m: those at the map's edges, 32 m out, lie across them.
    let (base, world) = setup(json!({ "voxel": 0.3, "stamps": corners.map(|(x, z)| post(x, z)) }));
    let matter = Matter::of(&world, base);
    for (x, z) in corners {
        assert!(matter.column_at(x, z).solid_at(18.5), "at ({x}, {z})");
    }
}

/// Sides whose product is more than 32 bits hold are no short lump's, on a target of 32 bits either.
#[test]
fn a_lump_s_sides_are_multiplied_out_in_full() {
    let side = u16::MAX as u64;
    let short = (side * side * side) as u32 as usize;
    let mut bytes = vec![0u8; 12];
    bytes.extend([u16::MAX.to_le_bytes(); 3].as_flattened());
    bytes.resize(bytes.len() + short, 0);
    assert_eq!(crate::Lump::decode(&bytes), None);
}
