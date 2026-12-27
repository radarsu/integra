use integra_math::vec::{cross, dot, sub};

use crate::block::Block;
use crate::earthen::Earthen;
use crate::kit::Kit;
use crate::lathe::Lathe;
use crate::lattice::{Lattice, Weave};
use crate::roof::{Ridge, RidgeEnd, Roof, TileKind, Tiles};
use crate::rope::{Rope, Streamers};
use crate::stairs::Stairs;
use crate::stones::{Bond, Stones};
use crate::sweep::{Axis, Path, Sweep};
use crate::vault::{Arch, Dome, DomeShape, Vault};
use crate::soft::{Cloth, Foliage, Litter, Tuft};
use crate::{Generator, Lod, Mesh};

/// Every generator, with what it is called.
fn all() -> Vec<(&'static str, Box<dyn Generator>)> {
    let roof = |kind| Roof {
        sag: 0.3,
        lift: 0.35,
        tiles: Tiles { kind, ..Tiles::default() },
        ridge: Some(Ridge { ends: RidgeEnd::Ogre, height: 0.32, width: 0.3, layers: 3, end_height: 0.45 }),
        ..Roof::slope(4.0, 2.4, 1.4)
    };
    vec![
        ("lathe", Box::new(Lathe::of(vec![[0.0, 0.0], [0.3, 0.0], [0.3, 0.2], [0.15, 0.3], [0.12, 1.2], [0.25, 1.4], [0.0, 1.6]]))),
        ("lathe faceted", Box::new(Lathe { facets: Some(8), ..Lathe::of(vec![[0.4, 0.0], [0.4, 0.3]]) })),
        (
            "sweep",
            Box::new(Sweep::of(
                vec![[0.05, 0.0], [0.05, 0.08], [0.0, 0.1], [-0.05, 0.08], [-0.05, 0.0]],
                Path::Points(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, -1.0], [2.0, 0.5, -1.0]]),
            )),
        ),
        (
            "sweep arc",
            Box::new(Sweep::of(
                vec![[0.04, -0.04], [0.04, 0.04], [-0.04, 0.04], [-0.04, -0.04]],
                Path::Arc { centre: [0.0; 3], radius: 1.0, from: 0.0, to: 180.0, axis: Axis::Z },
            )),
        ),
        ("roof round", Box::new(roof(TileKind::Round))),
        ("roof slate", Box::new(roof(TileKind::Slate))),
        ("roof hip", Box::new(Roof { inset: [1.0, 1.0], ..roof(TileKind::Round) })),
        ("lattice shoji", Box::new(lattice(Weave::Shoji))),
        ("lattice kumiko", Box::new(lattice(Weave::Kumiko))),
        ("lattice jali", Box::new(lattice(Weave::Jali))),
        ("lattice slats", Box::new(lattice(Weave::Slats))),
        (
            "rope",
            Box::new(Rope {
                note: None,
                path: Path::Hang { from: [-1.5, 2.0, 0.0], to: [1.5, 2.0, 0.0], sag: 0.3 },
                radius: 0.06,
                strands: 3,
                lay: None,
                fat: 0.5,
            }),
        ),
        (
            "streamers",
            Box::new(Streamers {
                note: None,
                path: Path::Hang { from: [-1.5, 2.0, 0.0], to: [1.5, 2.0, 0.0], sag: 0.3 },
                count: 4,
                length: 0.4,
                width: 0.06,
                folds: 4,
            }),
        ),
        ("stones ashlar", Box::new(stones(Bond::Ashlar))),
        ("stones polygonal", Box::new(stones(Bond::Polygonal))),
        ("stones rubble", Box::new(stones(Bond::Rubble))),
        (
            "earthen",
            Box::new(Earthen {
                note: None,
                width: 1.2,
                depth: 2.0,
                height: 3.0,
                batter: 0.05,
                lean: 0.25,
                round: 0.15,
                lumps: 0.02,
                seed: 3,
            }),
        ),
        ("dome", Box::new(Dome { note: None, radius: 2.0, rise: 2.0, shape: DomeShape::Round, drum: 0.5, lip: 0.06, sides: [32, 16, 10] })),
        ("dome onion", Box::new(Dome { note: None, radius: 1.0, rise: 1.8, shape: DomeShape::Onion, drum: 0.0, lip: 0.0, sides: [32, 16, 10] })),
        ("dome pointed", Box::new(Dome { note: None, radius: 1.0, rise: 1.8, shape: DomeShape::Pointed, drum: 0.0, lip: 0.0, sides: [32, 16, 10] })),
        ("vault", Box::new(Vault { note: None, span: 3.0, rise: 1.5, length: 4.0, thickness: 0.3, pointed: 0.0 })),
        (
            "arch",
            Box::new(Arch { note: None, span: 2.4, rise: 1.4, thickness: 0.35, depth: 0.5, voussoirs: 11, joint: 0.012, pointed: 0.3, keystone: 0.05 }),
        ),
        ("stairs", Box::new(Stairs { note: None, steps: 6, rise: 0.18, going: 0.28, width: 1.6, tread: 0.05, nosing: 0.03, string: 0.06 })),
        ("block", Box::new(Block { note: None, min: [-0.3, 0.0, -0.2], max: [0.3, 0.5, 0.2], bevel: 0.03 })),
        ("block thin", Box::new(Block { note: None, min: [-0.3, 0.0, -0.01], max: [0.3, 0.5, 0.01], bevel: 0.03 })),
        (
            "cloth",
            Box::new(Cloth { note: None, width: 1.2, height: 0.9, panels: 3, gap: 0.03, sag: 0.0, billow: 0.05, folds: 2, fold: 0.02, level: false }),
        ),
        (
            "cloth level",
            Box::new(Cloth { note: None, width: 3.0, height: 2.0, panels: 1, gap: 0.0, sag: 0.12, billow: 0.0, folds: 0, fold: 0.0, level: true }),
        ),
        (
            "tuft",
            Box::new(Tuft { note: None, blades: 9, height: [0.2, 0.35], width: 0.03, spread: 0.05, lean: 0.3, bend: 0.4, leaf: false, seed: 1 }),
        ),
        ("tuft leaf", Box::new(Tuft { note: None, blades: 6, height: [0.3, 0.5], width: 0.12, spread: 0.0, lean: 0.5, bend: 0.3, leaf: true, seed: 2 })),
        ("foliage", Box::new(Foliage { note: None, radius: [0.5, 0.4, 0.45], lumps: 0.15, leaves: 30, leaf: 0.08, seed: 3 })),
        ("litter", Box::new(Litter { note: None, count: 12, radius: 0.6, size: [0.04, 0.08], height: 0.0, curl: 0.2, seed: 4 })),
        ("litter pebbles", Box::new(Litter { note: None, count: 10, radius: 0.5, size: [0.05, 0.12], height: 0.4, curl: 0.0, seed: 5 })),
    ]
}

fn lattice(weave: Weave) -> Lattice {
    Lattice { note: None, width: 1.2, height: 1.8, depth: 0.04, frame: 0.05, weave, cell: 0.2, bar: 0.014 }
}

fn stones(bond: Bond) -> Stones {
    Stones {
        note: None,
        width: 3.0,
        height: 2.0,
        bond,
        course: 0.32,
        length: 0.55,
        joint: 0.014,
        bevel: 0.018,
        bulge: 0.025,
        batter: 0.15,
        seed: 2,
    }
}

/// How many of a mesh's triangles face the way their vertices' normals do.
fn agreeing(mesh: &Mesh) -> f32 {
    let mut good = 0;
    for t in mesh.indices.as_chunks::<3>().0 {
        let v = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
        let f = cross(sub(v[1].position, v[0].position), sub(v[2].position, v[0].position));
        let n = [0, 1, 2].map(|k| v[0].normal[k] + v[1].normal[k] + v[2].normal[k]);
        if dot(f, n) > 0.0 {
            good += 1;
        }
    }
    good as f32 / mesh.triangles().max(1) as f32
}

#[test]
fn every_generator_makes_every_level_facing_out_and_coarser_away() {
    for (name, g) in all() {
        let levels = g.lods(0);
        for (k, mesh) in levels.0.iter().enumerate() {
            assert!(!mesh.is_empty(), "{name}: level {k} is empty");
            for v in &mesh.vertices {
                assert!(v.position.iter().chain(&v.normal).chain([&v.u, &v.rise]).all(|x| x.is_finite()), "{name}: {v:?}");
                let l = dot(v.normal, v.normal);
                assert!((l - 1.0).abs() < 1e-3, "{name}: level {k}: a normal of length {l}");
            }
            assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.vertices.len()), "{name}: an index out of range");
            let share = agreeing(mesh);
            assert!(share > 0.97, "{name}: level {k}: only {share:.3} of its triangles face as their normals");
        }
        let [near, mid, far] = &levels.0;
        assert!(near.triangles() >= mid.triangles() && mid.triangles() >= far.triangles(), "{name}: {} {} {}", near.triangles(), mid.triangles(), far.triangles());
        // The silhouette stays: the far level spans what the near one does.
        let (a, b) = (near.bounds(), far.bounds());
        for k in 0..3 {
            assert!((a.0[k] - b.0[k]).abs() < 0.12 && (a.1[k] - b.1[k]).abs() < 0.12, "{name}: far {b:?} near {a:?}");
        }
    }
}

#[test]
fn a_thin_blocks_top_is_flat_and_faces_up_however_wide_its_bevel() {
    // Thin across, thin along, thin through, and none of them.
    for size in [[0.02, 1.0, 0.6], [0.6, 1.0, 0.02], [0.6, 0.02, 0.6], [0.6, 0.5, 0.6]] {
        for bevel in [0.004, 0.02, 0.3] {
            let block = Block { note: None, min: [0.0; 3], max: size, bevel };
            let mesh = block.mesh(Lod::Near, 0);
            let mut top = 0.0;
            for t in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize].position);
                if a[1] == size[1] && b[1] == size[1] && c[1] == size[1] {
                    let up = cross(sub(b, a), sub(c, a))[1] * 0.5;
                    assert!(up > 0.0, "{block:?}: a triangle of its top faces down");
                    top += up;
                }
            }
            // The most it can be cut is a fifth of its plan's narrow side, twice from either side.
            let narrow = size[0].min(size[2]);
            assert!(top > narrow * 0.15 * (size[0].max(size[2]) - narrow), "{block:?}: {top} m² of top");
            assert!(agreeing(&mesh) == 1.0, "{block:?}");
        }
    }
}

#[test]
fn a_lathe_faces_away_from_its_axis() {
    let lathe = Lathe::of(vec![[0.3, 0.0], [0.2, 0.5], [0.3, 1.0]]);
    let mesh = lathe.mesh(Lod::Near, 0);
    for v in &mesh.vertices {
        let radial = [v.position[0], 0.0, v.position[2]];
        if dot(radial, radial) > 0.01 && v.normal[1].abs() < 0.9 {
            assert!(dot(radial, v.normal) > 0.0, "{v:?}");
        }
    }
}

#[test]
fn a_roof_s_tiles_lie_under_its_surface() {
    for kind in [TileKind::Round, TileKind::Slate, TileKind::None] {
        let roof = Roof { sag: 0.25, tiles: Tiles { kind, ..Tiles::default() }, ..Roof::slope(3.0, 2.0, 1.2) };
        for lod in Lod::ALL {
            for v in &roof.mesh(lod, 0).vertices {
                let e = -v.position[2];
                if e < 0.03 {
                    // The end tiles, capping the eave's front.
                    assert!(e > -0.05, "{kind:?} {lod:?}: {:?} out in front of the eave", v.position);
                    continue;
                }
                let top = roof.surface(v.position[0], e)[1];
                assert!(v.position[1] <= top + 0.006, "{kind:?} {lod:?}: {:?} over {top}", v.position);
                assert!(v.position[1] >= top - roof.thickness * 1.8 - 0.02, "{kind:?} {lod:?}: {:?} under its slab", v.position);
            }
        }
    }
}

#[test]
fn a_roof_follows_a_given_section() {
    let section = vec![[-0.8, -0.4], [0.0, 0.0], [1.0, 0.45], [2.5, 1.5]];
    let roof = Roof { section: Some(section.clone()), ..Roof::slope(3.0, 0.0, 0.0) };
    for p in &section {
        assert!((roof.rise_at(p[0]) - p[1]).abs() < 1e-4);
    }
    // Between its points, never outside them.
    for k in 0..100 {
        let e = -0.8 + 3.3 * k as f32 / 99.0;
        let y = roof.rise_at(e);
        assert!((-0.4..=1.5).contains(&y));
    }
    assert_eq!(roof.span(), (-0.8, 2.5));
}

#[test]
fn a_kit_parses_and_builds_its_parts() {
    let text = r##"{
      "name": "test", "lods": [10, 30], "budget": [100000, 20000, 5000],
      "slots": { "stone": { "preview": { "color": "#808080", "pattern": "rock" } },
                 "wood": { "preview": { "color": "#604020" } } },
      "parts": [
        { "slot": "stone", "shape": { "lathe": { "profile": [[0.2, 0], [0.2, 1]] } } },
        { "slot": "wood", "at": [0.5, 0, 0], "repeat": { "around": 4 },
          "shape": { "block": { "min": [-0.05, 0, -0.05], "max": [0.05, 1, 0.05] } } },
        { "slot": "wood", "at": [0.4, 1, 0], "repeat": { "mirror": "x" }, "levels": [true, true, false],
          "shape": { "block": { "min": [-0.05, 0, -0.05], "max": [0.05, 0.2, 0.05] } } }
      ]
    }"##;
    let kit = Kit::from_json(text).expect("a kit");
    assert_eq!(kit.slots, ["stone", "wood"]);
    let lods = kit.build(&|_| None, crate::Parts::All).expect("built");
    kit.check_budget(&lods).expect("within");
    let wood: Vec<_> = lods.0[0].vertices.iter().filter(|v| v.material == 1).collect();
    // Four posts round and a pair mirrored.
    let xs: Vec<f32> = wood.iter().map(|v| v.position[0]).collect();
    assert!(xs.iter().any(|&x| x > 0.5) && xs.iter().any(|&x| x < -0.5));
    assert!(lods.0[2].triangles() < lods.0[1].triangles());
    assert!(Kit::from_json(&text.replace("\"slot\": \"stone\"", "\"slot\": \"glass\"")).is_err());
}

fn named(name: &str) -> Box<dyn Generator> {
    all().into_iter().find(|(n, _)| *n == name).expect("a generator of that name").1
}

/// Each triangle by its corners' positions, turned to start at its least, sorted: what is drawn,
/// whatever the order.
fn drawn(mesh: &Mesh) -> Vec<[[u32; 3]; 3]> {
    let mut out: Vec<[[u32; 3]; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let p = t.map(|i| mesh.vertices[i as usize].position.map(f32::to_bits));
            let k = (0..3).min_by_key(|&k| p[k]).unwrap_or(0);
            [p[k], p[(k + 1) % 3], p[(k + 2) % 3]]
        })
        .collect();
    out.sort();
    out
}

#[test]
fn drawing_order_draws_the_same_and_misses_the_cache_less() {
    for (name, g) in all() {
        let mesh = g.mesh(Lod::Near, 0);
        let before = crate::order::stats(&mesh.indices, mesh.vertices.len());
        let mut ordered = mesh.clone();
        let (n, m) = (ordered.vertices.len(), ordered.indices.len());
        if let Some(remap) = crate::order::order(&mut ordered.indices, &[m], n, &[n]) {
            crate::order::permute(&mut ordered.vertices, &remap);
        }
        assert_eq!(drawn(&mesh), drawn(&ordered), "{name}: draws something else");
        let after = crate::order::stats(&ordered.indices, n);
        // Tuned for the FIFO cache; an order that happened to suit the larger LRU one may lose a
        // little there.
        assert!(after.fifo_acmr <= before.fifo_acmr * 1.02, "{name}: {before:?} → {after:?}");
        assert!(after.lru_acmr <= before.lru_acmr * 1.15, "{name}: {before:?} → {after:?}");
        // Vertices by first use.
        let mut next = 0;
        for &i in &ordered.indices {
            assert!(i <= next, "{name}: vertex {i} before {next}");
            next = next.max(i + 1);
        }
    }
}

#[test]
fn drawing_order_keeps_vertices_within_their_spans() {
    // Two meshes side by side, the second's vertices a span of their own, its triangles a group.
    let a = named("earthen").mesh(Lod::Near, 0);
    let b = Lathe::of(vec![[0.3, 0.0], [0.3, 1.0]]).mesh(Lod::Near, 1);
    let mut both = a.clone();
    both.append(&b);
    let (split, groups) = (a.vertices.len(), [a.indices.len(), both.indices.len()]);
    let n = both.vertices.len();
    let mut ordered = both.clone();
    let remap =
        crate::order::order(&mut ordered.indices, &groups, n, &[split, n]).expect("the earthen mass's vertices move");
    crate::order::permute(&mut ordered.vertices, &remap);
    assert!(ordered.vertices[..split].iter().all(|v| v.material == 0));
    assert!(ordered.vertices[split..].iter().all(|v| v.material == 1));
    assert!(ordered.indices[..groups[0]].iter().all(|&i| (i as usize) < split));
    assert_eq!(drawn(&both), drawn(&ordered));
}

/// How far `points` lie from `mesh`'s surface at most (sampled at its vertices and triangle
/// centres both ways), metres: a symmetric Hausdorff distance on samples.
fn hausdorff(a: &Mesh, b: &Mesh) -> f32 {
    fn samples(m: &Mesh) -> Vec<[f32; 3]> {
        let mut out: Vec<[f32; 3]> = m.vertices.iter().map(|v| v.position).collect();
        for t in m.indices.as_chunks::<3>().0 {
            let p = t.map(|i| m.vertices[i as usize].position);
            out.push([0, 1, 2].map(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0));
        }
        out
    }
    fn to_triangle(p: [f32; 3], t: [[f32; 3]; 3]) -> f32 {
        // Ericson's closest point on a triangle.
        let [a, b, c] = t;
        let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
        let (d1, d2) = (dot(ab, ap), dot(ac, ap));
        let at = |s: f32, u: f32| [0, 1, 2].map(|k| a[k] + ab[k] * s + ac[k] * u);
        let q = if d1 <= 0.0 && d2 <= 0.0 {
            a
        } else {
            let bp = sub(p, b);
            let (d3, d4) = (dot(ab, bp), dot(ac, bp));
            let cp = sub(p, c);
            let (d5, d6) = (dot(ab, cp), dot(ac, cp));
            let (va, vb, vc) = (d3 * d6 - d5 * d4, d5 * d2 - d1 * d6, d1 * d4 - d3 * d2);
            if d3 >= 0.0 && d4 <= d3 {
                b
            } else if d6 >= 0.0 && d5 <= d6 {
                c
            } else if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
                at(d1 / (d1 - d3), 0.0)
            } else if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
                at(0.0, d2 / (d2 - d6))
            } else if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
                let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
                [0, 1, 2].map(|k| b[k] + (c[k] - b[k]) * w)
            } else {
                let denom = 1.0 / (va + vb + vc);
                at(vb * denom, vc * denom)
            }
        };
        let d = sub(p, q);
        dot(d, d).sqrt()
    }
    let one_way = |from: &Mesh, to: &Mesh| {
        let tris: Vec<[[f32; 3]; 3]> =
            to.indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| to.vertices[i as usize].position)).collect();
        samples(from)
            .iter()
            .map(|&p| tris.iter().map(|&t| to_triangle(p, t)).fold(f32::MAX, f32::min))
            .fold(0.0, f32::max)
    };
    one_way(a, b).max(one_way(b, a))
}

#[test]
fn simplifying_keeps_the_shape_facing_out() {
    // Dense, smooth surfaces, as a baked model's (a generator's coarse rings and flat-shaded
    // boxes are not what this is for).
    for name in ["earthen", "roof round", "rope"] {
        let mesh = named(name).mesh(Lod::Near, 0);
        let (lo, hi) = mesh.bounds();
        let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max);
        let target = mesh.triangles() / 4;
        let (coarse, error) = crate::simplify::simplify(&mesh, &[(target, 1.0)]).remove(0);
        assert!(coarse.triangles() <= target, "{name}: {} of {target}", coarse.triangles());
        assert!(coarse.triangles() >= target / 2, "{name}: {} for {target}: too far", coarse.triangles());
        assert!(coarse.indices.iter().all(|&i| (i as usize) < coarse.vertices.len()));
        let share = agreeing(&coarse);
        assert!(share > 0.97, "{name}: only {share:.3} of its triangles face as their normals");
        let off = hausdorff(&mesh, &coarse) / size;
        assert!(off < 0.02, "{name}: {off:.4} of its size off (quadric error {error:.4})");
    }
}

#[test]
fn simplifying_keeps_a_border_where_it_was() {
    // A bumpy open sheet: its rim may only slide along itself.
    let n = 24;
    let mut mesh = Mesh::default();
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (i as f32 / n as f32 * 2.0 - 1.0, j as f32 / n as f32 * 2.0 - 1.0);
            let y = 0.15 * (1.0 - x * x) * (1.0 - z * z);
            mesh.vertices.push(crate::round_vertex([x, y, z], [0.0, 1.0, 0.0], 0, x, z, true));
        }
    }
    let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
    for j in 0..n {
        for i in 0..n {
            mesh.indices.extend([at(i, j), at(i, j + 1), at(i + 1, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]);
        }
    }
    let (coarse, _) = crate::simplify::simplify(&mesh, &[(mesh.triangles() / 8, 1.0)]).remove(0);
    assert!(coarse.triangles() <= mesh.triangles() / 8);
    // Every open edge left lies on the rim, and the rim's corners stay.
    let edge = |a: u32, b: u32| {
        coarse.indices.as_chunks::<3>().0.iter().any(|t| (0..3).any(|k| t[k] == a && t[(k + 1) % 3] == b))
    };
    for t in coarse.indices.as_chunks::<3>().0 {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if !edge(b, a) {
                let (p, q) = (coarse.vertices[a as usize].position, coarse.vertices[b as usize].position);
                let rim = |p: [f32; 3]| p[0].abs() == 1.0 || p[2].abs() == 1.0;
                assert!(rim(p) && rim(q) && (p[0] == q[0] || p[2] == q[2]), "an open edge off the rim: {p:?} {q:?}");
            }
        }
    }
    for corner in [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]] {
        assert!(
            coarse.vertices.iter().any(|v| v.position[0] == corner[0] && v.position[2] == corner[1]),
            "corner {corner:?} gone"
        );
    }
    assert!(hausdorff(&mesh, &coarse) < 0.03);
}

#[test]
fn triangulation_covers_polygon_in_winding() {
    use crate::shape::triangulate;

    let cross2 = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| -> f32 {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let poly_area = |pts: &[[f32; 2]]| -> f32 {
        let n = pts.len();
        (0..n).map(|k| pts[k][0] * pts[(k + 1) % n][1] - pts[(k + 1) % n][0] * pts[k][1]).sum::<f32>() * 0.5
    };
    let tri_sum = |pts: &[[f32; 2]], tris: &[[usize; 3]]| -> f32 {
        tris.iter().map(|&[a, b, c]| cross2(pts[a], pts[b], pts[c]) * 0.5).sum()
    };

    assert!(triangulate(&[]).is_empty());
    assert!(triangulate(&[[0.0, 0.0], [1.0, 0.0]]).is_empty());

    let circle_ccw: Vec<[f32; 2]> = (0..128)
        .map(|i| {
            let t = i as f32 / 128.0 * std::f32::consts::TAU;
            [t.cos() * 2.0, t.sin() * 2.0]
        })
        .collect();
    let mut circle_cw = circle_ccw.clone();
    circle_cw.reverse();

    let star: Vec<[f32; 2]> = (0..32)
        .map(|i| {
            let r = if i % 2 == 0 { 2.0 } else { 0.8 };
            let t = i as f32 / 32.0 * std::f32::consts::TAU;
            [t.cos() * r, t.sin() * r]
        })
        .collect();

    let l_shape = vec![
        [0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]
    ];

    let chevron = vec![[0.0, 0.0], [2.0, 1.0], [0.0, 2.0], [0.5, 1.0]];

    for (name, poly) in [
        ("circle CCW (128)", circle_ccw),
        ("circle CW (128)", circle_cw),
        ("star (32)", star),
        ("L-shape", l_shape),
        ("chevron", chevron),
    ] {
        let expected_area = poly_area(&poly);
        let tris = triangulate(&poly);
        assert_eq!(tris.len(), poly.len() - 2, "{name}: triangle count");
        let sum = tri_sum(&poly, &tris);
        assert!(
            (sum - expected_area).abs() < 1e-3 * expected_area.abs().max(1.0),
            "{name}: area mismatch: expected {expected_area}, got {sum}"
        );
        for &[a, b, c] in &tris {
            assert!(a < poly.len() && b < poly.len() && c < poly.len());
            let a_tri = cross2(poly[a], poly[b], poly[c]);
            if expected_area > 0.0 {
                assert!(a_tri >= -1e-6, "{name}: CCW triangle has negative area: {a_tri}");
            } else {
                assert!(a_tri <= 1e-6, "{name}: CW triangle has positive area: {a_tri}");
            }
        }
    }
}

#[test]
fn triangulation_with_repeated_points() {
    use crate::shape::triangulate;

    let cross2 = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| -> f32 {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };

    // A zigzag band whose outline repeats a vertex at each end of the seam.
    let poly = vec![
        [1.0, 4.7737], [3.0, 4.0659], [3.0, 4.0659], [5.0, 5.2707], [7.0, 5.7242],
        [7.4291, 5.4248], [9.0, 4.3292], [11.0, 5.5517], [13.0, 4.6233], [15.0, 5.6498],
        [17.0, 4.345], [19.0, 4.0435], [18.0, 0.7361], [16.0, 0.4084], [14.0, 0.6946],
        [12.0, 0.1879], [10.0, 0.9635], [8.0, 0.0871], [6.0, 0.6188], [4.0, 0.9614],
        [2.0, 0.9229], [0.0, 0.1161], [0.0, 0.1161],
    ];
    let expected_area: f32 = (0..poly.len())
        .map(|k| {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f32>()
        * 0.5;
    assert!(expected_area < 0.0);

    let tris = triangulate(&poly);
    let sum: f32 = tris.iter().map(|&[a, b, c]| cross2(poly[a], poly[b], poly[c]) * 0.5).sum();
    assert!(
        (sum - expected_area).abs() < 1e-3 * expected_area.abs(),
        "area mismatch: expected {expected_area}, got {sum}"
    );
    for &[a, b, c] in &tris {
        assert!(a < poly.len() && b < poly.len() && c < poly.len());
        assert!(cross2(poly[a], poly[b], poly[c]) <= 1e-6, "triangle wound against the polygon");
    }
}

/// Two faces meeting along an edge meet exactly: an edge each has to itself, a hair from the
/// other's, is a crack, through which what is behind sparkles as the camera moves.
#[test]
fn no_face_parts_from_its_neighbour_by_a_hair() {
    const HAIR: f32 = 0.005;
    let mut cracked = Vec::new();
    for (name, g) in all() {
        for lod in Lod::ALL {
            let mesh = g.mesh(lod, 0);
            // The edges only one triangle has, with the way it faces.
            let mut edges: std::collections::BTreeMap<[[u32; 3]; 2], Vec<([[f32; 3]; 2], [f32; 3])>> = Default::default();
            for t in mesh.indices.as_chunks::<3>().0 {
                let p = t.map(|v| mesh.vertices[v as usize].position);
                let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
                for k in 0..3 {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    let mut key = [a, b].map(|q| q.map(|c| (c + 0.0).to_bits()));
                    key.sort_unstable();
                    edges.entry(key).or_default().push(([a, b], n));
                }
            }
            let open: Vec<_> = edges.into_values().filter(|e| e.len() == 1).map(|e| e[0]).collect();
            let near = |a: [f32; 3], b: [f32; 3]| dot(sub(a, b), sub(a, b)) < HAIR * HAIR;
            let long = |e: &[[f32; 3]; 2]| !near(e[0], e[1]);
            // Its neighbour runs along it the other way and faces the same way.
            let cracks = open.iter().enumerate().flat_map(|(i, x)| open[i + 1..].iter().map(move |y| (x, y))).filter(|((e, n), (f, m))| {
                near(e[0], f[1]) && near(e[1], f[0]) && long(e) && dot(*n, *m) > 0.5 * (dot(*n, *n) * dot(*m, *m)).sqrt()
            });
            let count = cracks.count();
            if count > 0 {
                cracked.push(format!("{name} {lod:?}: {count}"));
            }
        }
    }
    assert!(cracked.is_empty(), "cracks: {cracked:?}");
}

#[test]
fn a_kit_s_plants_are_grown_as_the_wild_s_and_stand_where_it_says() {
    use integra_props::{Pattern, Shading};
    let sapling = |at: &str| {
        format!(
            r##"{{"name": "sapling", "seed": 3, "at": {at}, "scale": 0.5, "plant": {{
            "height": [2, 2], "trunk": {{"radius": 0.1, "colors": ["#55504a"]}},
            "branches": [{{"count": [6, 6], "from": 0.4, "angle": [40, 60], "length": [1, 1]}}],
            "leaves": {{"pattern": "broad", "size": [0.3, 0.3], "density": 12, "angle": [20, 60], "colors": ["#a8321e"]}}}}}}"##
        )
    };
    let kit = |plants: &str, budget: &str| {
        crate::Kit::from_json(&format!(r#"{{"name": "yard", "lods": [10, 30], "budget": {budget}, "plants": [{plants}]}}"#))
    };
    // A kit may be its plants alone, but not nothing; a plant that cannot be built is refused.
    assert!(kit("", "[1, 1, 1]").expect_err("empty").contains("parts and plants"));
    let bare = sapling("[0, 0, 0]").replace(r##"["#a8321e"]"##, "[]");
    assert!(kit(&bare, "[1, 1, 1]").expect_err("no colour").contains("leaves.colors"));

    let one = kit(&sapling("[4, 1, 0]"), "[9000, 9000, 9000]").expect("reads");
    let levels = one.plants();
    for level in &levels {
        // Bark and leaves each a part of their own, the leaves' cards marked as a tended plant's.
        let shadings: Vec<Shading> = level.iter().map(|p| p.shading).collect();
        assert_eq!(shadings, [Shading::Bark, Shading::Foliage]);
        let marked = Pattern::Broad.code() + Pattern::TENDED;
        assert!(level[1].vertices.iter().all(|v| v.params[2] == marked));
    }
    let lods = one.build(&|_| None, crate::Parts::All).expect("builds");
    let triangles = one.triangles(&lods);
    assert!(triangles[0] > triangles[1] && triangles[1] > triangles[2] && triangles[2] > 0, "{triangles:?}");
    // Half as large as its recipe, its foot at the place it was given.
    let (lo, hi) = one.bounds(&lods);
    assert!((0.9..1.0).contains(&lo[1]) && hi[1] > 1.8 && hi[1] < 2.8, "{lo:?} to {hi:?}");
    assert!(lo[0] > 3.0 && hi[0] < 5.0, "{lo:?} to {hi:?}");
    // They count against its budget, and two plants of one kind are one part a shading.
    let tight = format!("[{}, 9000, 9000]", triangles[0] - 1);
    assert!(kit(&sapling("[4, 1, 0]"), &tight).expect("reads").check_budget(&lods).is_err());
    let two = kit(&format!("{}, {}", sapling("[0, 0, 0]"), sapling("[4, 1, 0]")), "[1, 1, 1]").expect("reads");
    assert_eq!(two.triangles(&lods), triangles.map(|n| 2 * n));
    assert!(two.plants().iter().all(|level| level.len() == 2));
}
