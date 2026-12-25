use integra_kernel::math::Vec3;

use crate::cell::{Grid, cut};
use crate::shapes::{cuboid, icosphere, torus};
use crate::*;

/// A vertex for the tests: where it is, and whether it is a break's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct V {
    p: [f32; 3],
    broken: bool,
}

impl Attributes for V {
    fn position(&self) -> [f32; 3] {
        self.p
    }
    fn lerp(&self, to: &Self, t: f32) -> V {
        V { p: std::array::from_fn(|i| self.p[i] + (to.p[i] - self.p[i]) * t), broken: self.broken }
    }
}

fn mesh_of(points: &[[f32; 3]]) -> Vec<V> {
    points.iter().map(|&p| V { p, broken: false }).collect()
}

fn broken(p: Point) -> V {
    V { p: p.position, broken: p.broken }
}

/// Area of a triangle.
fn area(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let (a, b, c) = (Vec3::from_array(a), Vec3::from_array(b), Vec3::from_array(c));
    (b - a).cross(c - a).length() * 0.5
}

/// Signed volume a fragment's triangles enclose.
fn enclosed(f: &Fractured<V>, k: usize) -> f32 {
    let r = &f.fragments[k];
    f.indices[r.indices.start as usize..r.indices.end as usize]
        .as_chunks::<3>().0.iter()
        .map(|t| {
            let p = |i: u32| Vec3::from_array(f.vertices[i as usize].p);
            p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
        })
        .sum()
}

#[test]
fn a_box_breaks_into_closed_convex_pieces_that_fill_it() {
    let region = Region::of_box([-1.0, 0.0, -0.5], [1.0, 1.5, 0.5]);
    let mut fracturer = Fracturer::new();
    for (count, seed) in [(1, 1), (5, 2), (16, 3), (64, 4)] {
        let sites = Sites::scatter(&region, count, seed, None);
        assert_eq!(sites.len(), count);
        let f = fracturer.hull(&region, &sites, broken);
        assert_eq!(f.fragments.len(), count, "a piece a site");
        let total: f32 = f.fragments.iter().map(|g| g.volume).sum();
        assert!((total - 3.0).abs() < 3e-3, "{count} pieces fill the box: {total}");
        for k in 0..f.fragments.len() {
            let v = enclosed(&f, k);
            assert!((v - f.fragments[k].volume).abs() < 1e-4 * count as f32, "piece {k} is closed: {v} {:?}", f.fragments[k]);
            let r = &f.fragments[k];
            assert!(r.vertices.end <= f.vertices.len() as u32 && r.indices.end <= f.indices.len() as u32);
            for i in &f.indices[r.indices.start as usize..r.indices.end as usize] {
                assert!(r.vertices.contains(i), "a piece's triangles name its own vertices");
            }
        }
        // Its outside is the box's; the rest is broken.
        let outside: f32 = f.indices.as_chunks::<3>().0.iter().filter(|t| !f.vertices[t[0] as usize].broken).map(|t| {
            area(f.vertices[t[0] as usize].p, f.vertices[t[1] as usize].p, f.vertices[t[2] as usize].p)
        }).sum();
        assert!((outside - 2.0 * (2.0 * 1.5 + 2.0 * 1.0 + 1.5 * 1.0)).abs() < 1e-3, "the box's own faces: {outside}");
    }
}

#[test]
fn a_cut_hull_breaks_within_its_cuts() {
    // A pitched roof's block: a box cut by two slopes.
    let bounds = integra_kernel::math::Aabb { min: Vec3::new(-2.0, 0.0, -1.0), max: Vec3::new(2.0, 2.0, 1.0) };
    let slopes = [
        Plane::through(Vec3::new(0.0, 2.0, 0.0), Vec3::new(1.0, 2.0, 0.0)),
        Plane::through(Vec3::new(0.0, 2.0, 0.0), Vec3::new(-1.0, 2.0, 0.0)),
    ];
    let hull = Hull::cut(bounds, &slopes).expect("a roof");
    let region = Region::of_hull(&hull);
    let sites = Sites::scatter(&region, 24, 9, Some([0.5, 1.8, 0.0]));
    let f = Fracturer::new().hull(&region, &sites, broken);
    let total: f32 = f.fragments.iter().map(|g| g.volume).sum();
    assert!((total - hull.volume()).abs() < 2e-3, "{total} against {}", hull.volume());
    assert!((region.volume() - hull.volume()).abs() < 1e-3);
    for v in &f.vertices {
        let p = Vec3::from_array(v.p);
        assert!(slopes.iter().all(|s| s.distance(p) < 1e-4), "{p:?} past a slope");
    }
}

#[test]
fn a_mesh_breaks_into_pieces_whose_skins_are_the_mesh() {
    let (points, indices) = icosphere(1.0, 3);
    let mesh = mesh_of(&points);
    let region = Region::hull_of_mesh(&mesh);
    let skin: f32 = indices.as_chunks::<3>().0.iter().map(|t| area(points[t[0] as usize], points[t[1] as usize], points[t[2] as usize])).sum();
    let solid: f32 = indices
        .as_chunks::<3>().0.iter()
        .map(|t| {
            let p = |i: u32| Vec3::from_array(points[i as usize]);
            p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
        })
        .sum();
    let mut fracturer = Fracturer::new();
    for (count, seed, impact) in [(2, 1, None), (12, 5, Some([0.0, 1.0, 0.0])), (40, 6, Some([0.7, 0.0, 0.7])), (64, 7, None)] {
        let sites = Sites::scatter(&region, count, seed, impact);
        let f = fracturer.mesh(&sites, &mesh, &indices, broken);
        assert_eq!(f.fragments.len(), count);
        // Every bit of the mesh's skin is in exactly one piece.
        let kept: f32 = f
            .indices
            .as_chunks::<3>().0.iter()
            .filter(|t| !f.vertices[t[0] as usize].broken)
            .map(|t| area(f.vertices[t[0] as usize].p, f.vertices[t[1] as usize].p, f.vertices[t[2] as usize].p))
            .sum();
        assert!((kept - skin).abs() < skin * 1e-4, "{count}: the skin {kept} against {skin}");
        // Each piece's skin lies in its own cell (its vertices nearest its site), and together
        // they enclose the mesh.
        let nearest = sites.nearest(&region);
        let mut total = 0.0;
        for (k, g) in f.fragments.iter().enumerate() {
            total += g.volume;
            let site = nearest.nearest(g.centroid);
            for v in &f.vertices[g.vertices.start as usize..g.vertices.end as usize] {
                let p = Vec3::from_array(v.p);
                let own = (p - Vec3::from_array(sites.point(site))).length();
                let best = sites.iter().map(|s| (p - Vec3::from_array(s)).length()).fold(f32::MAX, f32::min);
                assert!(own <= best + 1e-4, "piece {k}'s vertex {p:?} lies in another cell");
            }
        }
        assert!((total - solid).abs() < solid * 2e-3, "{count}: {total} against the mesh's {solid}");
        for k in 0..f.fragments.len() {
            assert!(closed(&f, k), "{count}: piece {k} is open");
        }
    }
}

#[test]
fn a_crate_breaks_across_its_big_faces() {
    // Two triangles a face: every piece but the corners' is cut from triangles it holds none of
    // the corners of.
    let (points, indices) = cuboid([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
    let mesh = mesh_of(&points);
    let region = Region::hull_of_mesh(&mesh);
    let sites = Sites::scatter(&region, 20, 3, None);
    let f = Fracturer::new().mesh(&sites, &mesh, &indices, broken);
    assert_eq!(f.fragments.len(), 20);
    let kept: f32 = f
        .indices
        .as_chunks::<3>().0.iter()
        .filter(|t| !f.vertices[t[0] as usize].broken)
        .map(|t| area(f.vertices[t[0] as usize].p, f.vertices[t[1] as usize].p, f.vertices[t[2] as usize].p))
        .sum();
    assert!((kept - 6.0).abs() < 1e-3, "{kept}");
    let total: f32 = f.fragments.iter().map(|g| g.volume).sum();
    assert!((total - 1.0).abs() < 0.02, "{total}");
}

#[test]
fn the_same_seed_breaks_the_same_way() {
    let (points, indices) = icosphere(0.8, 2);
    let mesh = mesh_of(&points);
    let region = Region::hull_of_mesh(&mesh);
    let a = Fracturer::new().mesh(&Sites::scatter(&region, 20, 42, Some([0.0, 0.8, 0.0])), &mesh, &indices, broken);
    let mut reused = Fracturer::new();
    let _ = reused.mesh(&Sites::scatter(&region, 50, 1, None), &mesh, &indices, broken);
    let b = reused.mesh(&Sites::scatter(&region, 20, 42, Some([0.0, 0.8, 0.0])), &mesh, &indices, broken);
    assert_eq!(a, b);
    let c = Fracturer::new().mesh(&Sites::scatter(&region, 20, 43, Some([0.0, 0.8, 0.0])), &mesh, &indices, broken);
    assert_ne!(a, c);
}

#[test]
fn sites_keep_apart_and_gather_round_an_impact() {
    let region = Region::of_box([0.0; 3], [2.0, 2.0, 2.0]);
    let spacing = crate::cell::cbrt(8.0 / 32.0);
    let impact = Vec3::new(1.0, 2.0, 1.0);
    let (mut near_even, mut near_struck) = (0.0, 0.0);
    for seed in 0..20 {
        let even = Sites::scatter(&region, 32, seed, None);
        let struck = Sites::scatter(&region, 32, seed, Some(impact.into_array()));
        for s in [&even, &struck] {
            assert_eq!(s.len(), 32);
            assert!(s.iter().all(|p| region.contains(p, 0.0)));
        }
        for (i, p) in even.points.iter().enumerate() {
            for q in &even.points[i + 1..] {
                assert!((*p - *q).length() >= SPACING * spacing * 0.7 * 0.999, "sites a sliver apart");
            }
        }
        near_even += even.points.iter().map(|p| (*p - impact).length()).sum::<f32>();
        near_struck += struck.points.iter().map(|p| (*p - impact).length()).sum::<f32>();
    }
    assert!(near_struck < near_even * 0.8, "gathered round the impact: {near_struck} against {near_even}");
}

#[test]
fn the_nearest_site_is_the_nearest() {
    let region = Region::of_box([-3.0, 0.0, -1.0], [3.0, 1.0, 1.0]);
    let want = |sites: &Sites, p: Vec3| {
        (0..sites.len())
            .min_by(|&a, &b| {
                let (da, db) = ((sites.points[a] - p).length_squared(), (sites.points[b] - p).length_squared());
                da.total_cmp(&db).then(a.cmp(&b))
            })
            .unwrap()
    };
    let mut rng = integra_math::random::Rng::seeded(3);
    // Spread evenly, and gathered round a blow at one end (most cubes empty, a few crowded).
    for sites in [Sites::scatter(&region, 50, 8, None), Sites::scatter(&region, 64, 8, Some([-3.0, 0.5, 0.0]))] {
        let nearest = sites.nearest(&region);
        for _ in 0..4000 {
            // Inside and round it.
            let p = Vec3::new(rng.range(-4.0, 4.0), rng.range(-1.0, 2.0), rng.range(-2.0, 2.0));
            assert_eq!(nearest.nearest(p.into_array()), want(&sites, p), "at {p:?}");
        }
    }
    // Sites on a lattice, asked halfway between them: of those as near, the first.
    let lattice = Sites::of((0..27).map(|i| [(i % 3) as f32 - 1.0, ((i / 3) % 3) as f32 * 0.5, (i / 9) as f32 - 1.0]));
    let nearest = lattice.nearest(&region);
    for i in 0..400 {
        let p = Vec3::new((i % 8) as f32 * 0.5 - 2.0, ((i / 8) % 5) as f32 * 0.25, (i / 40) as f32 * 0.25 - 1.0);
        assert_eq!(nearest.nearest(p.into_array()), want(&lattice, p), "at {p:?}");
    }
    // One site, and none in most of the grid's cubes.
    let one = Sites::of([[0.1, 0.2, 0.3]]);
    let mut grid = Grid::default();
    grid.build(&one.points, Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0));
    assert_eq!(grid.nearest(&one.points, Vec3::new(0.9, -0.9, 0.9)), 0);
}

#[test]
fn an_edge_is_cut_at_one_point_from_either_end() {
    let mut rng = integra_math::random::Rng::seeded(5);
    for _ in 0..10_000 {
        let a = Vec3::new(rng.signed(), rng.signed(), rng.signed());
        let b = Vec3::new(rng.signed(), rng.signed(), rng.signed());
        let plane = Plane::through(Vec3::new(rng.signed(), rng.signed(), rng.signed()) * 0.2, Vec3::from_array(rng.direction()));
        let (da, db) = (plane.distance(a), plane.distance(b));
        if da * db >= 0.0 {
            continue;
        }
        assert_eq!(cut(a, b, da, db), cut(b, a, db, da));
    }
}

#[test]
fn a_region_round_a_mesh_holds_it_closely() {
    let (points, _) = icosphere(2.0, 4);
    let region = Region::hull_of(points.iter().copied());
    assert!(points.iter().all(|p| region.contains(*p, 0.0)));
    // A sphere's: within 5% of its volume.
    let ball = 4.0 / 3.0 * std::f32::consts::PI * 8.0;
    assert!(region.volume() > ball * 0.98 && region.volume() < ball * 1.05, "{}", region.volume());
}

#[test]
fn pieces_made_elsewhere_are_measured() {
    let (points, indices) = cuboid([0.0; 3], [1.0, 2.0, 3.0]);
    let mut f = Fractured::default();
    f.push(&mesh_of(&points), &indices);
    f.push(&mesh_of(&points), &indices);
    assert_eq!(f.fragments.len(), 2);
    let g = &f.fragments[1];
    assert!((g.volume - 6.0).abs() < 1e-4);
    assert!(g.centroid.iter().zip([0.5, 1.0, 1.5]).all(|(a, b)| (a - b).abs() < 1e-5));
    assert_eq!(g.vertices, 24..48);
    assert!(f.indices[g.indices.start as usize..].iter().all(|i| (24..48).contains(i)));
}

/// How many of a fragment's edges have no triangle on their other side.
fn open_edges(f: &Fractured<V>, k: usize) -> usize {
    let mut sides = std::collections::HashMap::new();
    let r = &f.fragments[k].indices;
    for t in f.indices[r.start as usize..r.end as usize].as_chunks::<3>().0 {
        let p = t.map(|i| f.vertices[i as usize].p.map(|x| (x + 0.0).to_bits()));
        for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
            *sides.entry((a, b)).or_insert(0i32) += 1;
            *sides.entry((b, a)).or_insert(0i32) -= 1;
        }
    }
    sides.values().filter(|&&n| n > 0).count()
}

#[test]
fn two_halves_of_a_fine_mesh_are_closed_to_the_last_corner() {
    // Each cut runs round some two hundred triangles.
    let (points, indices) = icosphere(1.0, 4);
    let mesh = mesh_of(&points);
    let sites = Sites::scatter(&Region::hull_of_mesh(&mesh), 2, 1, None);
    let f = Fracturer::new().mesh(&sites, &mesh, &indices, broken);
    assert_eq!(f.fragments.len(), 2);
    for k in 0..2 {
        assert_eq!(open_edges(&f, k), 0, "piece {k}");
    }
}

/// Whether a fragment's surface is closed: the volume it encloses is the same seen from two
/// places either side of it.
fn closed(f: &Fractured<V>, k: usize) -> bool {
    let r = &f.fragments[k];
    let from = |o: Vec3| -> f32 {
        f.indices[r.indices.start as usize..r.indices.end as usize]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |i: u32| Vec3::from_array(f.vertices[i as usize].p) - o;
                p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
            })
            .sum()
    };
    let (c, s) = (Vec3::from_array(r.centroid), r.radius.max(1e-3) * 2.0);
    let (a, b) = (from(c + Vec3::new(s, -s, s)), from(c - Vec3::new(s, s, -s)));
    (a - b).abs() <= 1e-3 * a.abs().max(1e-6) && a > 0.0
}

fn enclosed_mesh(points: &[[f32; 3]], indices: &[u32]) -> f32 {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let p = |i: u32| Vec3::from_array(points[i as usize]);
            p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
        })
        .sum()
}

#[test]
fn a_ring_breaks_into_closed_pieces_cut_exactly_to_it() {
    // Hollow in the middle: the convex solid round it would fill the hole; the pieces must not.
    let (points, indices) = torus(1.0, 0.35, 48, 16);
    let mesh = mesh_of(&points);
    let region = Region::hull_of_mesh(&mesh);
    let solid = enclosed_mesh(&points, &indices);
    let mut fracturer = Fracturer::new();
    for (count, seed) in [(6, 1), (16, 2), (40, 3)] {
        let sites = Sites::scatter(&region, count, seed, Some([1.0, 0.35, 0.0]));
        let f = fracturer.mesh(&sites, &mesh, &indices, broken);
        assert!(!f.fragments.is_empty());
        let total: f32 = f.fragments.iter().map(|g| g.volume).sum();
        assert!((total - solid).abs() < solid * 2e-3, "{count}: {total} against the ring's {solid}");
        for k in 0..f.fragments.len() {
            assert!(closed(&f, k), "{count}: piece {k} is open");
        }
        // Nothing of any piece in the hole.
        for v in &f.vertices {
            let across = (v.p[0] * v.p[0] + v.p[2] * v.p[2]).sqrt();
            // (The mesh's straight edges dip 1.4 mm inside its round.)
            assert!(across >= 1.0 - 0.35 - 3e-3, "{count}: a piece reaches into the hole at {:?}", v.p);
        }
    }
}

#[test]
fn a_mesh_of_two_shells_breaks_each_closed() {
    // Two balls overlapping, one mesh: each part outlined on its own.
    let (a, ai) = icosphere(0.6, 3);
    let (b, bi) = icosphere(0.5, 3);
    let mut points: Vec<[f32; 3]> = a.clone();
    points.extend(b.iter().map(|p| [p[0] + 0.7, p[1], p[2]]));
    let mut indices = ai.clone();
    indices.extend(bi.iter().map(|i| i + a.len() as u32));
    let mesh = mesh_of(&points);
    let region = Region::hull_of_mesh(&mesh);
    let solid = enclosed_mesh(&points, &indices);
    let sites = Sites::scatter(&region, 24, 5, None);
    let f = Fracturer::new().mesh(&sites, &mesh, &indices, broken);
    let total: f32 = f.fragments.iter().map(|g| g.volume).sum();
    // The overlap is counted once for each ball, as the two shells enclose it.
    assert!((total - solid).abs() < solid * 3e-3, "{total} against {solid}");
    for k in 0..f.fragments.len() {
        assert!(closed(&f, k), "piece {k} is open");
    }
}


/// Sites as unkindly placed as they come: on a lattice (eight cells to a corner), a hair off one,
/// in a row, two by two in one place, on the box's own corners and faces, and outside it.
fn unkind(kind: usize, lo: Vec3, hi: Vec3, r: &mut integra_math::random::Rng) -> Sites {
    let hair = if kind == 1 { 2e-6 } else { 0.0 };
    let mut shares: Vec<[f32; 3]> = Vec::new();
    for i in 0..27 {
        let step = [i % 3, i / 3 % 3, i / 9];
        let share = std::array::from_fn(|a| match kind {
            0 | 1 => (step[a] as f32 + 0.5) / 3.0 + r.range(-1.0, 1.0) * hair,
            2 => (i as f32 + 0.5) / 27.0,
            3 if i % 2 == 1 => shares[i - 1][a],
            3 => r.range(0.0, 1.0),
            4 => step[a] as f32 * 0.5,
            _ => r.range(-0.6, 1.6),
        });
        shares.push(share);
    }
    let (lo, hi) = (lo.into_array(), hi.into_array());
    Sites::of(shares.iter().map(|s| std::array::from_fn(|a| lo[a] + (hi[a] - lo[a]) * s[a])))
}

#[test]
fn however_its_sites_lie_a_region_breaks_into_closed_pieces_that_fill_it() {
    let mut r = integra_math::random::Rng::seeded(77);
    let mut fracturer = Fracturer::new();
    for round in 0..600 {
        // From a plank to a wall, some of them cut.
        let deep = if round % 5 == 0 { 0.02 } else { r.range(0.05, 4.0) };
        let half = Vec3::new(r.range(0.05, 4.0), r.range(0.05, 4.0), deep) * 0.5;
        let cuts: Vec<Plane> = (0..round % 4)
            .map(|_| Plane { normal: Vec3::from_array(r.direction()), offset: r.range(0.0, 0.4) * half.length() })
            .collect();
        let region = Region::of_planes((-half).into_array(), half.into_array(), &cuts);
        let f = fracturer.hull(&region, &unkind(round % 6, -half, half, &mut r), broken);
        let total: f32 = f.fragments.iter().map(|g| g.volume).sum();
        assert!((total - region.volume()).abs() <= 1e-3 * region.volume(), "round {round}: {total} of {}", region.volume());
        // What a piece's faces enclose is the same from anywhere, to rounding.
        let least = 1e-6 * half.length().powi(3);
        for (k, g) in f.fragments.iter().enumerate() {
            assert!((enclosed(&f, k) - g.volume).abs() < 1e-3 * g.volume + least, "round {round}, piece {k} is closed");
        }
    }
}
