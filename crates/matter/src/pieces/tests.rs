use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use integra_fracture::{Attributes, Fractured};
use integra_kernel::math::Vec3;
use integra_kernel::serde_json::{Value, json};
use integra_kernel::{Schema, View, World};
use integra_terrain::mesh::Vertex;
use integra_terrain::{Land, Recipe};

use super::*;
use crate::{Base, Budget, Config, FULL, Head, Matter, Op, Page, Shape, Unsettled, index, settle, split, unsettle, voxel};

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

static BASE: LazyLock<Arc<Base>> = LazyLock::new(|| {
    let c = json!({
        "voxel": 0.25, "depth": 2.0, "soil_depth": 0.5, "deep": "rock",
        "ground": { "default": "soil", "zones": { "rock": "rock" } },
        "materials": [
            { "name": "soil", "resistance": 0.1, "color": [0.3, 0.2, 0.1], "look": "soil" },
            { "name": "rock", "resistance": 0.5, "color": [0.4, 0.4, 0.4], "look": "rock" },
            { "name": "stone", "resistance": 0.4, "color": [0.6, 0.6, 0.6], "look": "rock" }
        ]
    });
    let zones: Vec<&str> = LAND.recipe.zones.rules.iter().map(|z| z.name.as_str()).collect();
    Arc::new(Base::new(Config::parse(&c, &zones).unwrap(), &LAND))
});

const STONE: u8 = 3;

/// A vertex of the tests' pieces: the ground's own.
#[derive(Clone, Copy, Debug, PartialEq)]
struct V(Vertex);

impl Attributes for V {
    fn position(&self) -> [f32; 3] {
        self.0.position
    }

    fn lerp(&self, to: &Self, t: f32) -> Self {
        let mut v = self.0;
        for e in 0..3 {
            v.position[e] += (to.0.position[e] - v.position[e]) * t;
        }
        V(v)
    }
}

/// A lump of stone `size` voxels at `min`, where `solid` says, full.
fn lump(min: [i32; 3], size: [i32; 3], solid: impl Fn(i32, i32, i32) -> bool) -> Lump {
    let mut voxels = vec![0u8; size.iter().map(|&n| n as usize).product()];
    for z in 0..size[2] {
        for x in 0..size[0] {
            for y in 0..size[1] {
                if solid(x, y, z) {
                    voxels[((z * size[0] + x) * size[1] + y) as usize] = voxel(STONE, FULL);
                }
            }
        }
    }
    Lump { min, size, voxels, step: 1 }
}

/// A pillar 2 × 6 × 2 m high over the valley's middle, its top part-filled.
fn pillar() -> Lump {
    let mut l = lump([120, 24, 120], [8, 24, 8], |_, _, _| true);
    for z in 0..8 {
        for x in 0..8 {
            l.voxels[((z * 8 + x) * 24 + 23) as usize] = voxel(STONE, 9);
        }
    }
    l
}

/// An arch: two legs 1 m square, 4 m apart, and the lintel over them.
fn arch() -> Lump {
    lump([100, 20, 100], [24, 20, 4], |x, y, _| y >= 16 || !(4..20).contains(&x))
}

fn centre(l: &Lump) -> [f32; 3] {
    let (lo, hi) = l.bounds(BASE.voxel_size());
    [0, 1, 2].map(|a| (lo[a] + hi[a]) * 0.5)
}

fn broken(l: &Lump, count: usize, seed: u64) -> (Vec<u16>, Fractured<V>) {
    let labels = cells(l, BASE.voxel_size(), count, seed);
    let made = pieces(l, &labels, &BASE, None, centre(l), V);
    (labels, made)
}

type P = [u32; 3];

fn key(p: [f32; 3]) -> P {
    p.map(f32::to_bits)
}

/// The directed edges of triangles `tris` (by position), each counted, those of the reverse
/// taken off: what is left is where they do not close.
fn open_edges(vertices: &[V], tris: &[u32]) -> Vec<(P, P)> {
    let mut count: BTreeMap<(P, P), i32> = BTreeMap::new();
    for t in tris.as_chunks::<3>().0 {
        for e in 0..3 {
            let (a, b) = (key(vertices[t[e] as usize].0.position), key(vertices[t[(e + 1) % 3] as usize].0.position));
            if a < b {
                *count.entry((a, b)).or_default() += 1;
            } else {
                *count.entry((b, a)).or_default() -= 1;
            }
        }
    }
    count.into_iter().filter(|(_, n)| *n != 0).map(|(e, _)| e).collect()
}

/// Every triangle of `f`'s pieces by its corners' positions (from its lowest), counted: a break's
/// two faces (one each side) cancel, so what is left is its outside.
fn outside(f: &Fractured<V>) -> BTreeMap<[P; 3], i32> {
    let mut out: BTreeMap<[P; 3], i32> = BTreeMap::new();
    for t in f.indices.as_chunks::<3>().0 {
        let p = t.map(|i| key(f.vertices[i as usize].0.position));
        let first = (0..3).min_by_key(|&k| p[k]).expect("three corners");
        let turned = [p[first], p[(first + 1) % 3], p[(first + 2) % 3]];
        let back = [turned[0], turned[2], turned[1]];
        match out.get_mut(&back) {
            Some(n) => {
                *n -= 1;
                if *n == 0 {
                    out.remove(&back);
                }
            }
            None => *out.entry(turned).or_default() += 1,
        }
    }
    out
}

#[test]
fn a_lump_packs_and_unpacks_to_itself() {
    let l = pillar();
    let bytes = l.encode();
    assert_eq!(bytes.len(), 18 + 8 * 24 * 8);
    assert_eq!(Lump::decode(&bytes), Some(l.clone()));
    assert_eq!(Lump::decode(&bytes[..bytes.len() - 1]), None);
    assert_eq!(Lump::decode(&bytes[..10]), None);
    // Half the resolution: a quarter of the columns, half the height, still a pillar.
    let coarse = l.coarser();
    assert_eq!((coarse.min, coarse.size, coarse.step), ([60, 12, 60], [4, 12, 4], 2));
    assert_eq!(coarse.count(), 4 * 12 * 4);
}

/// A pillar stood on the valley, its foot then dug through: what the collapse takes out is the
/// pillar's top, and its lump holds exactly those voxels as they were.
#[test]
fn an_island_s_lump_is_its_voxels_as_they_were() {
    let base = BASE.clone();
    let schema = Schema::builder()
        .component::<Page>(View::Always)
        .component::<Head>(View::Always)
        .component::<Unsettled>(View::Always)
        .build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });
    let (x, z) = (2.0, 3.0);
    let g = LAND.ground.height_at(x, z);
    let foot = Shape::Box { min: Vec3::new(x - 0.5, g - 1.0, z - 0.5), max: Vec3::new(x + 0.5, g + 4.0, z + 0.5) };
    Matter::apply(&mut world, &base, &[Op::Fill { shape: foot, material: STONE }], 1);
    let before = Matter::of(&world, base.clone());
    let cut = Shape::Box { min: Vec3::new(x - 1.5, g - 1.5, z - 1.5), max: Vec3::new(x + 1.5, g + 0.6, z + 1.5) };
    let dug = Matter::apply(&mut world, &base, &[Op::Carve { shape: cut, strength: 1000.0 }], 2);
    unsettle(&mut world, &dug.changed);
    let settled = settle(&mut world, &base, Budget::default(), 2);
    assert_eq!(settled.islands.len(), 1, "the pillar's top falls");
    let island = &settled.islands[0];
    let lump = island.lump().expect("a small box");
    assert_eq!(lump.count(), island.count());
    let read = |v: [i32; 3]| {
        let (bx, lx) = split(v[0]);
        let (by, ly) = split(v[1]);
        let (bz, lz) = split(v[2]);
        before.brick([bx, by, bz])[index(lx, ly, lz)]
    };
    for v in &island.voxels {
        let l = [0, 1, 2].map(|a| v[a] - lump.min[a]);
        assert_eq!(lump.at(l[0], l[1], l[2]), read(*v), "voxel {v:?}");
        assert!(fill(read(*v)) > 0);
    }
    // Packed and unpacked, the same.
    assert_eq!(Lump::decode(&lump.encode()), Some(lump));
}

/// The cells tile the lump: every solid voxel in one, as many as asked, each piece closed and
/// facing out, their volumes the whole's together.
#[test]
fn a_lump_s_cells_tile_it_and_each_piece_is_closed() {
    for (name, l, count) in [("pillar", pillar(), 14), ("arch", arch(), 9), ("one", pillar(), 1)] {
        let (labels, made) = broken(&l, count, 7);
        for (i, &v) in l.voxels.iter().enumerate() {
            assert_eq!(fill(v) >= SOLID, labels[i] != EMPTY, "{name}: voxel {i}");
        }
        let used: std::collections::BTreeSet<u16> = labels.iter().copied().filter(|&c| c != EMPTY).collect();
        assert_eq!(used.len(), count, "{name}: cells used");
        assert_eq!(made.fragments.len(), count, "{name}: pieces");
        let whole = pieces(&l, &cells(&l, BASE.voxel_size(), 1, 7), &BASE, None, centre(&l), V);
        let whole_volume = whole.fragments[0].volume;
        let mut volume = 0.0;
        for (k, f) in made.fragments.iter().enumerate() {
            let tris = &made.indices[f.indices.start as usize..f.indices.end as usize];
            assert!(open_edges(&made.vertices, tris).is_empty(), "{name}: piece {k} is closed");
            assert!(f.volume > 0.0, "{name}: piece {k} faces out ({})", f.volume);
            volume += f.volume;
        }
        assert!((volume - whole_volume).abs() < whole_volume * 1e-4, "{name}: {volume} of {whole_volume} m³");
    }
}

/// Held whole, the pieces show no crack: their breaks meet face to face (each break's two faces
/// the same points, wound against each other), and what is left is the lump's own skin, point for
/// point, as one piece of it is drawn.
#[test]
fn a_lump_s_pieces_show_no_crack_held_whole() {
    for (name, l) in [("pillar", pillar()), ("arch", arch())] {
        let (_, made) = broken(&l, 16, 3);
        let whole = pieces(&l, &cells(&l, BASE.voxel_size(), 1, 3), &BASE, None, centre(&l), V);
        let (a, b) = (outside(&made), outside(&whole));
        assert_eq!(a.len(), b.len(), "{name}: the skin's triangles");
        assert_eq!(a, b, "{name}: the pieces' outside is the whole's");
        // And looks the same: every skin vertex of a piece is one of the whole's, as it is.
        let skin: std::collections::BTreeMap<P, Vertex> =
            whole.vertices.iter().map(|v| (key(v.0.position), v.0)).collect();
        let mut shared = 0;
        for v in &made.vertices {
            if let Some(w) = skin.get(&key(v.0.position))
                && v.0.occlusion != BREAK_OCCLUSION
            {
                assert_eq!(v.0, *w, "{name}: a skin vertex as the whole draws it");
                shared += 1;
            }
        }
        assert!(shared >= whole.vertices.len(), "{name}: {shared} skin vertices");
    }
}

/// Gathered towards where it strikes: the pieces in the pillar's lower half are smaller than those
/// in its upper.
#[test]
fn a_lump_breaks_smaller_where_it_strikes() {
    let l = lump([120, 24, 120], [8, 32, 8], |_, _, _| true);
    let (_, made) = broken(&l, 24, 11);
    // The pieces are placed about the lump's middle.
    let middle = 0.0;
    let (mut low, mut high) = (Vec::new(), Vec::new());
    for f in &made.fragments {
        if f.centroid[1] < middle { low.push(f.volume) } else { high.push(f.volume) }
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    assert!(low.len() > high.len(), "{} pieces low, {} high", low.len(), high.len());
    assert!(mean(&low) < mean(&high), "low {:.3} m³, high {:.3} m³", mean(&low), mean(&high));
}

/// What a lump's pieces cost, by its size: well within a worker's moment for the largest island
/// the collapse takes out (24,000 voxels), measured (the best of a few runs).
#[test]
fn a_lump_s_pieces_cost_little() {
    let sizes = [
        ("pillar 2 × 6 × 2 m, 1,536 voxels", lump([120, 24, 120], [8, 24, 8], |_, _, _| true)),
        ("arch 6 × 5 × 1 m, 1,600 voxels", arch()),
        ("wall 6 × 4 × 1 m, 6,144 voxels", lump([100, 20, 100], [24, 16, 16], |_, _, z| !(4..12).contains(&z))),
        ("block 5 × 6 × 5 m, 24,000 voxels", lump([100, 20, 100], [20, 60, 20], |_, _, _| true)),
    ];
    for (name, l) in sizes {
        for count in [1, 14, 32, 64] {
            let mut best = f64::MAX;
            let mut triangles = 0;
            for _ in 0..3 {
                let start = Instant::now();
                let (_, made) = broken(&l, count, 5);
                best = best.min(start.elapsed().as_secs_f64() * 1e6);
                triangles = made.triangles();
            }
            eprintln!("{name}: {count} pieces, {triangles} triangles in {best:.0} µs");
            assert!(best < 200_000.0, "{name} in {count} pieces: {best:.0} µs");
        }
    }
}

/// What packing an island's shape adds to the tick that takes it out (`Island::lump`, encoded and
/// kept as a content node, as the game's collapse does): the largest island the collapse finds
/// (24,000 voxels), measured: about a quarter of a millisecond, once, in the tick it falls.
#[test]
fn packing_an_island_s_shape_costs_little() {
    for (name, size) in [("pillar, 1,536 voxels", [8, 24, 8]), ("block, 24,000 voxels", [20, 60, 20])] {
        let mut voxels = Vec::new();
        for z in 0..size[2] {
            for x in 0..size[0] {
                for y in 0..size[1] {
                    voxels.push([100 + x, 20 + y, 100 + z]);
                }
            }
        }
        let island = crate::Island {
            values: vec![voxel(STONE, FULL); voxels.len()],
            voxels,
            min: [100, 20, 100],
            max: [100 + size[0] - 1, 20 + size[1] - 1, 100 + size[2] - 1],
            bounds: integra_kernel::math::Aabb { min: Vec3::ZERO, max: Vec3::ONE },
            volume: [0.0; crate::MATERIALS],
            center: Vec3::ZERO,
        };
        let mut best = f64::MAX;
        for k in 0..5 {
            let start = Instant::now();
            let mut lump = island.lump().expect("packed");
            // Each pass a node of its own (the store keeps what it has seen once).
            lump.voxels[0] = k;
            let hash = integra_kernel::content::put(&[], lump.encode());
            best = best.min(start.elapsed().as_secs_f64() * 1e6);
            assert!(!hash.is_none());
        }
        eprintln!("{name}: packed and kept in {best:.1} µs");
        assert!(best < 2_000.0, "{name}: {best:.1} µs");
    }
}

/// Made coarser, eight voxels of which half or more are solid are one full voxel, and fewer than
/// half none: side by side, eight with four solid (their bottom), with three, and with five.
#[test]
fn a_coarser_voxel_is_full_where_half_or_more_of_its_eight_are_solid() {
    let l = lump([0, 0, 0], [6, 2, 2], |x, y, z| match x / 2 {
        0 => y == 0,
        1 => y == 0 && (x, z) != (3, 1),
        _ => y == 0 || (x, z) == (5, 1),
    });
    let coarse = l.coarser();
    assert_eq!((coarse.min, coarse.size, coarse.step), ([0, 0, 0], [3, 1, 1], 2));
    assert_eq!(coarse.at(0, 0, 0), voxel(STONE, FULL), "half of them");
    assert_eq!(coarse.at(1, 0, 0), 0, "fewer than half");
    assert_eq!(coarse.at(2, 0, 0), voxel(STONE, FULL), "more than half");
}

/// A block of stone filled in the air over the valley, held by nothing, falls: its island's
/// volume is the block's, a metre square and 0.6 m high (its top voxels part-filled), all stone.
#[test]
fn an_island_s_volume_is_the_matter_it_holds() {
    let base = BASE.clone();
    let schema = Schema::builder()
        .component::<Page>(View::Always)
        .component::<Head>(View::Always)
        .component::<Unsettled>(View::Always)
        .build();
    let mut world = World::new(Arc::new(schema));
    world.insert_resource(Head { base: base.fingerprint(), ..Head::default() });
    let (x, z) = (30.0, 30.0);
    let y = (LAND.ground.height_at(x + 0.5, z + 0.5) / 0.25).ceil() * 0.25 + 1.5;
    let block = Shape::Box { min: Vec3::new(x, y, z), max: Vec3::new(x + 1.0, y + 0.6, z + 1.0) };
    let made = Matter::apply(&mut world, &base, &[Op::Fill { shape: block, material: STONE }], 1);
    unsettle(&mut world, &made.changed);
    let settled = settle(&mut world, &base, Budget::default(), 2);
    assert_eq!(settled.islands.len(), 1, "the block falls");
    let island = &settled.islands[0];
    assert_eq!(island.count(), 4 * 3 * 4);
    assert!((island.total() - 0.6).abs() < 1e-4, "{} m³", island.total());
    assert_eq!((island.material(), island.volume[usize::from(STONE)]), (STONE, island.total()));
}
