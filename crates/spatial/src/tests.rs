#[test]
fn sweep_keeps_the_rounded_step_endpoint_and_exact_slab_order() {
    use integra_kernel::math::{Aabb, Vec3};

    let target = Aabb { min: Vec3::new(1.0, -1.0, -1.0), max: Vec3::new(2.0, 1.0, 1.0) };
    let tie = -f32::EPSILON * 0.5;
    let sweep = |x, other| {
        let from = Vec3::new(x, 0.0, 0.0);
        crate::sweep(from, from, Vec3::ZERO, &target, other)
    };
    assert_eq!(sweep(tie, Vec3::new(-1.0, 0.0, 0.0)), Some(1.0));
    assert_eq!(sweep(tie.next_down(), Vec3::new(-1.0, 0.0, 0.0)), None);
    // At the x entry, the y slab has already ended, even though both fractions round to 1.
    assert_eq!(sweep(tie, Vec3::new(-1.0, -1.0, 0.0)), None);
}

#[test]
fn entry_face_keeps_f32_face_ties_and_f64_hit_decisions() {
    use integra_kernel::math::{Aabb, Vec3};

    let mut target = Aabb { min: Vec3::new(1.0, 1.75, -1.0), max: Vec3::new(4.0, 4.0, 1.0) };
    let from = Vec3::new(-33_554_432.0, -33_554_432.0, 0.0);
    let contact = |b: &Aabb| crate::entry_face(b, from, Vec3::ZERO, Vec3::ZERO);

    // The true entry is through Y, but the face times tie at 1 in f32, so X wins.
    assert_eq!(contact(&target), Some((Vec3::new(1.0, 1.75, 0.0), Vec3::new(-1.0, 0.0, 0.0))));
    // The X slab now ends before the Y entry. Their f32 times still tie.
    target.max.x = 1.5;
    assert_eq!(contact(&target), None);
}

#[test]
fn entry_face_does_not_reject_infinite_displacement_as_a_finite_miss() {
    use integra_kernel::math::{Aabb, Vec3};

    let target = Aabb { min: Vec3::new(-2.0, -1.0, -1.0), max: Vec3::new(-1.0, 1.0, 1.0) };
    let from = Vec3::new(1.0, 0.0, 0.0);
    let to = Vec3::new(f32::INFINITY, 0.0, 0.0);
    // Both X parameters round to zero. Contact reconstruction clamps its NaN X to the box.
    assert_eq!(
        crate::entry_face(&target, from, to, Vec3::ZERO),
        Some((Vec3::new(-2.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)))
    );
}

mod hulls {
    use crate::hull::{Hull, Plane, Probe};
    use integra_kernel::math::{Aabb, Vec3};

    fn v(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn a_walker_in_the_skin_of_a_slope_goes_up_along_it_whatever_the_rounding() {
        // A stair's ramp (a generated town's, where a walker stalled half way up): rising 0.75 m a metre
        // towards +z, a walker's soles a few hundredths of a millimetre off it, in the skin.
        let bounds = Aabb { min: v(-32.717823, 3.8948174, -49.89415), max: v(-31.617823, 6.7948174, -46.02748) };
        let ramp = Hull::cut(bounds, &[Plane { normal: v(0.0, 0.8, -0.6), offset: 33.052345 }]).unwrap();
        let walker = Probe::Walker { half: v(0.4, 0.9, 0.4), walkable: 0.7 };
        let at = v(-32.167824, 7.026069, -46.919193);
        let n = ramp.cuts()[0].normal;
        // Its walk across, turned along the slope as a walker's is: rounding leaves it pointing a
        // hair into the slope, which is still along it, not into it.
        let across = v(0.0, 0.0, 6.2283463) * (1.0 / 60.0);
        let up = across + v(0.0, -(n.x * across.x + n.z * across.z) / n.y, 0.0);
        assert!(n.dot(up) < 0.0 && n.dot(up) > -1e-7, "rounding points it in: {}", n.dot(up));
        assert!(ramp.sweep(at, up, walker, 1e-3).is_none(), "along the slope, nothing is met");
        // Nor when its soles are at the very edge of the skin, where rounding may put them a hair
        // outside it: a hair into the slope is still along it, never met at once.
        let edge = at + n * (1e-3 + ramp.depth(at, walker));
        assert!(ramp.sweep(edge, up, walker, 1e-3).is_none(), "along the slope at the skin's edge");
        // Into it, it is met at once.
        assert_eq!(ramp.sweep(at, v(0.0, -0.05, 0.1), walker, 1e-3).map(|c| c.t), Some(0.0));
    }
}

mod index {
    use crate::hull::{Hull, Plane};
    use crate::{HullIndex, Segment};
    use integra_kernel::Random;
    use integra_kernel::math::{Aabb, Vec3};

    fn point(r: &mut Random, size: f32) -> Vec3 {
        Vec3::new(r.range(-size, size), r.range(-size * 0.2, size * 0.2), r.range(-size, size))
    }

    /// Boxes of every size, some cut (roofs), some flush with others and some on whole numbers,
    /// where a ray's slab distances round alike.
    fn hulls(r: &mut Random, n: usize) -> Vec<Hull> {
        (0..n)
            .map(|k| {
                let c = point(r, 60.0);
                let c = if k % 5 == 0 { Vec3::new(c.x.round(), c.y.round(), c.z.round()) } else { c };
                let h = Vec3::new(r.range(0.05, 4.0), r.range(0.05, 3.0), r.range(0.05, 4.0));
                let h = if k % 7 == 0 { Vec3::new(h.x * 20.0, 0.1, h.z) } else { h };
                let bounds = Aabb::from_center(c, h);
                if k % 3 == 0 {
                    let n = Vec3::new(r.range(-1.0, 1.0), 1.0, r.range(-1.0, 1.0)).normalize_or_zero();
                    Hull::cut(bounds, &[Plane { normal: n, offset: n.dot(c) }]).unwrap_or(Hull::boxed(bounds))
                } else {
                    Hull::boxed(bounds)
                }
            })
            .collect()
    }

    #[test]
    fn an_index_answers_every_line_and_region_as_testing_each_hull_does() {
        let mut r = Random::seeded(7);
        for n in [0, 1, 3, 9, 40, 300, 2000] {
            let hulls = hulls(&mut r, n);
            let index = HullIndex::new(hulls.clone());
            let mut found = Vec::new();
            for k in 0..4000 {
                let from = point(&mut r, 70.0);
                let to = match k % 4 {
                    // Axis-aligned lines (a zero in the direction), and lines ending on a face.
                    0 => Vec3::new(from.x + r.range(-80.0, 80.0), from.y, from.z),
                    1 if n > 0 => hulls[k % n].bounds.max,
                    _ => point(&mut r, 70.0),
                };
                // Grazing counted and not, as sight and a climber's way ask.
                for graze in [0.0, 1e-4] {
                    let line = Segment::new(from, to, 1e-3, graze);
                    assert_eq!(
                        index.clear(&line),
                        line.clear_of(&hulls),
                        "{n} hulls, {from:?} → {to:?}, graze {graze}"
                    );
                }
                let region =
                    Aabb::from_center(from, Vec3::new(r.range(0.0, 6.0), r.range(0.0, 6.0), r.range(0.0, 6.0)));
                found.clear();
                index.overlapping(&region, &mut found);
                let each: Vec<u32> = (0..n as u32).filter(|&i| hulls[i as usize].bounds.overlaps(&region)).collect();
                assert_eq!(found, each, "{n} hulls, region {region:?}");
            }
        }
    }
}

/// Numbers far past any map, and none at all.
const WILD: [f32; 8] = [1e7, -1e7, 1e30, -1e30, f32::MAX, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];

mod wild {
    use super::WILD;
    use crate::{BodyIndex, Hull, HullIndex, Segment};
    use integra_kernel::Random;
    use integra_kernel::math::{Aabb, Vec3};

    /// A point near the middle, now and then with a wild number or a few in it.
    fn point(r: &mut Random) -> Vec3 {
        let mut axis = |size: f32| if r.below(4) == 0 { WILD[r.below(8) as usize] } else { r.range(-size, size) };
        Vec3::new(axis(30.0), axis(4.0), axis(30.0))
    }

    /// A box, most of them near the middle, some to a wild corner or nowhere.
    fn boxed(r: &mut Random) -> Aabb {
        let near = Vec3::new(r.range(-30.0, 30.0), r.range(-4.0, 4.0), r.range(-30.0, 30.0));
        let half = Vec3::new(r.range(0.1, 3.0), r.range(0.1, 3.0), r.range(0.1, 3.0));
        match r.below(8) {
            0 => Aabb { min: point(r), max: point(r) },
            1 => Aabb::from_center(point(r), half),
            2 => {
                let to = point(r);
                Aabb { min: near.min(to), max: near.max(to) }
            }
            _ => Aabb::from_center(near, half),
        }
    }

    /// Such a box, but one that is one: a solid's least corner is no further than its most.
    fn solid(r: &mut Random) -> Hull {
        loop {
            let b = boxed(r);
            if b.min.x <= b.max.x && b.min.y <= b.max.y && b.min.z <= b.max.z {
                return Hull::boxed(b);
            }
        }
    }

    #[test]
    fn an_index_answers_as_testing_each_does_wherever_what_it_holds_and_is_asked_lies() {
        let mut r = Random::seeded(23);
        for n in [3, 40, 200] {
            for _ in 0..20 {
                let hulls: Vec<Hull> = (0..n).map(|_| solid(&mut r)).collect();
                let index = HullIndex::new(hulls.clone());
                let mut boxes: Vec<Aabb> = (0..n).map(|_| boxed(&mut r)).collect();
                let mut bodies = BodyIndex::of(2.0, boxes.iter().copied());
                for _ in 0..100 {
                    let line = Segment::new(point(&mut r), point(&mut r), 1e-3, 0.0);
                    assert_eq!(index.clear(&line), line.clear_of(&hulls), "{n} hulls, {line:?}");
                    let region = boxed(&mut r);
                    let mut found = Vec::new();
                    index.overlapping(&region, &mut found);
                    let each: Vec<u32> =
                        (0..n as u32).filter(|&i| hulls[i as usize].bounds.overlaps(&region)).collect();
                    assert_eq!(found, each, "{n} hulls, {region:?}");
                    let slot = r.below(n as u32);
                    boxes[slot as usize] = boxed(&mut r);
                    bodies.set(slot, boxes[slot as usize]);
                    found.clear();
                    bodies.overlapping(&region, &mut found);
                    assert_eq!(found, super::bodies::brute(&boxes, &region), "{n} bodies, {region:?}");
                }
            }
        }
    }
}

mod segment {
    use crate::Segment;
    use crate::hull::{Hull, Plane};
    use integra_kernel::math::{Aabb, Vec3};

    fn v(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn unit() -> Hull {
        Hull::boxed(Aabb { min: v(0.0, 0.0, 0.0), max: v(1.0, 1.0, 1.0) })
    }

    #[test]
    fn a_line_through_a_solid_is_blocked_and_one_past_it_is_clear() {
        assert!(Segment::new(v(-1.0, 0.5, 0.5), v(2.0, 0.5, 0.5), 1e-3, 0.0).crosses(&unit()));
        assert!(!Segment::new(v(-1.0, 1.5, 0.5), v(2.0, 1.5, 0.5), 1e-3, 0.0).crosses(&unit()));
        // Over a roof's slope is clear of the roof, under it is not.
        let roof = Hull::cut(
            Aabb { min: v(0.0, 0.0, 0.0), max: v(2.0, 2.0, 1.0) },
            &[Plane { normal: v(1.0, 1.0, 0.0).normalize_or_zero(), offset: 2.0f32.sqrt() }],
        )
        .unwrap();
        assert!(!Segment::new(v(1.6, 1.6, -1.0), v(1.6, 1.6, 2.0), 1e-3, 0.0).crosses(&roof));
        assert!(Segment::new(v(0.5, 0.5, -1.0), v(0.5, 0.5, 2.0), 1e-3, 0.0).crosses(&roof));
    }

    #[test]
    fn what_touches_either_end_within_its_margin_does_not_count() {
        // An eye on a wall's face, and a target on the far face of another.
        assert!(!Segment::new(v(1.0005, 0.5, 0.5), v(3.0, 0.5, 0.5), 1e-3, 0.0).crosses(&unit()));
        assert!(!Segment::new(v(-2.0, 0.5, 0.5), v(-0.0005, 0.5, 0.5), 1e-3, 0.0).crosses(&unit()));
        // Further in than the margin, it counts.
        assert!(Segment::new(v(-2.0, 0.5, 0.5), v(0.01, 0.5, 0.5), 1e-3, 0.0).crosses(&unit()));
        // No longer than its two margins: nothing between its ends, even inside a solid.
        assert!(!Segment::new(v(0.5, 0.5, 0.5), v(0.5015, 0.5, 0.5), 1e-3, 0.0).crosses(&unit()));
        assert!(Segment::new(v(0.5, 0.5, 0.5), v(0.5, 0.5, 0.5), 0.0, 0.0).clear_of(&[unit()]));
    }

    #[test]
    fn a_line_that_only_clips_an_edge_grazes_it_where_grazing_is_allowed() {
        // Across the box's top edge along x = 1, y = 1, cutting `e` off its corner: through it
        // for about `e` of its length.
        let across = |e: f32, graze| Segment::new(v(-1.0, 3.0 - e, 0.5), v(3.0 - e, -1.0, 0.5), 1e-4, graze);
        assert!(across(1e-5, 0.0).crosses(&unit()), "sight counts the slightest clip");
        assert!(!across(1e-5, 1e-4).crosses(&unit()), "a climber's way only grazes it");
        assert!(!across(0.0, 1e-4).crosses(&unit()), "nor touching the edge");
        assert!(across(0.01, 1e-4).crosses(&unit()), "through it, not grazing");
        // Along a face is through it all the way, not a graze.
        assert!(Segment::new(v(-1.0, 1.0, 0.5), v(2.0, 1.0, 0.5), 1e-4, 1e-4).crosses(&unit()));
    }
}

mod grid {
    use crate::Grid;

    #[test]
    fn a_box_put_in_is_found_from_every_cell_it_touches_once_a_query() {
        let mut grid: Grid<u32> = Grid::new(2.0);
        grid.insert([0.5, 0.5], 1);
        grid.insert_box([-3.0, 0.5], [5.0, 0.7], 2);
        grid.insert([20.0, 20.0], 3);
        // The cells the box touches and one more each way.
        assert_eq!(grid.gathered([4.5, 0.5], [4.5, 0.5], 1, |&v| v), vec![2]);
        assert_eq!(grid.gathered([-1.0, -1.0], [1.0, 1.0], 0, |&v| v), vec![1, 2]);
        assert_eq!(grid.gathered([-10.0, -10.0], [30.0, 30.0], 0, |&v| v), vec![1, 2, 3]);
        assert!(grid.gathered([10.0, -10.0], [12.0, -8.0], 1, |&v| v).is_empty());
        // Candidates come once for each cell reached: a box in many cells, many times.
        assert_eq!(grid.candidates([0.5, 0.5], 2.0).filter(|&&v| v == 2).count(), 3);
        assert_eq!(grid.candidates([0.5, 0.5], 2.0).filter(|&&v| v == 1).count(), 1);
    }

    /// `reaches` says of a point exactly whether what was put in there is among the candidates:
    /// on cell edges, at negative coordinates and with no radius alike.
    #[test]
    fn a_point_is_reached_exactly_when_what_is_there_is_a_candidate() {
        let points: Vec<[f32; 2]> =
            (-12..=12).flat_map(|x| (-12..=12).map(move |z| [x as f32 * 0.75, z as f32 * 0.75 - 0.1])).collect();
        let mut grid: Grid<usize> = Grid::new(2.0);
        for (i, &p) in points.iter().enumerate() {
            grid.insert(p, i);
        }
        for at in [[0.0, 0.0], [-3.9, 2.0], [4.0, -6.01], [7.3, 7.3]] {
            for radius in [0.0, 0.5, 2.0, 3.99, 4.0, 5.2] {
                let found: std::collections::BTreeSet<usize> = grid.candidates(at, radius).copied().collect();
                for (i, &p) in points.iter().enumerate() {
                    assert_eq!(grid.reaches(at, radius, p), found.contains(&i), "{p:?} from {at:?} within {radius}");
                }
            }
        }
    }

    /// A box is in every cell it touches, those of its far corner too, and in none beyond.
    #[test]
    fn a_box_is_a_candidate_in_every_cell_it_touches_to_its_far_corner() {
        let mut grid: Grid<u32> = Grid::new(1.0);
        grid.insert_box([0.5, 0.5], [2.5, 1.5], 7);
        for x in -1..=3 {
            for z in -1..=2 {
                let inside = (0..=2).contains(&x) && (0..=1).contains(&z);
                let found: Vec<u32> = grid.candidates([x as f32 + 0.5, z as f32 + 0.5], 0.0).copied().collect();
                assert_eq!(found, if inside { vec![7] } else { vec![] }, "cell ({x}, {z})");
            }
        }
    }
}

mod bodies {
    use crate::BodyIndex;
    use integra_kernel::Random;
    use integra_kernel::math::{Aabb, Vec3};

    fn meets(b: &Aabb, r: &Aabb) -> bool {
        b.min.x <= r.max.x
            && b.max.x >= r.min.x
            && b.min.y <= r.max.y
            && b.max.y >= r.min.y
            && b.min.z <= r.max.z
            && b.max.z >= r.min.z
    }

    fn boxed(r: &mut Random, size: f32) -> Aabb {
        let at = Vec3::new(r.range(-size, size), r.range(-2.0, 2.0), r.range(-size, size));
        // Mostly bodies, now and then something long (a felled trunk, a wall) or flat.
        let half = match r.range(0.0, 1.0) {
            p if p < 0.8 => Vec3::new(r.range(0.1, 1.0), r.range(0.1, 1.0), r.range(0.1, 1.0)),
            p if p < 0.95 => Vec3::new(r.range(0.0, 12.0), r.range(0.0, 1.0), r.range(0.0, 3.0)),
            _ => Vec3::new(r.range(20.0, 90.0), 0.5, r.range(20.0, 90.0)),
        };
        Aabb::from_center(at, half)
    }

    pub fn brute(boxes: &[Aabb], region: &Aabb) -> Vec<u32> {
        (0..boxes.len() as u32).filter(|&i| meets(&boxes[i as usize], region)).collect()
    }

    /// Every query answers what testing every box in turn answers, ascending, as the boxes are
    /// pushed, moved a little, moved far and grown: on cell edges, at negative coordinates, for
    /// regions of no size, regions bigger than everything and regions past any cell.
    #[test]
    fn every_query_is_what_testing_every_box_gives_however_they_moved() {
        let mut r = Random::seeded(17);
        for (cell, count) in [(0.5, 300), (2.0, 300), (4.0, 300), (16.0, 300), (2.0, 20), (2.0, BodyIndex::FEW - 3)] {
            // A few boxes, tested in turn, grow past the most that are (pushed one after
            // another) and are bucketed from then on.
            let mut boxes: Vec<Aabb> = (0..count).map(|_| boxed(&mut r, 60.0)).collect();
            let mut index = BodyIndex::of(cell, boxes.iter().copied());
            for round in 0..40 {
                for _ in 0..60 {
                    let slot = (r.range(0.0, boxes.len() as f32) as usize).min(boxes.len() - 1);
                    let b = &mut boxes[slot];
                    *b = match round % 3 {
                        0 => b.translated(Vec3::new(r.range(-0.6, 0.6), r.range(-0.2, 0.2), r.range(-0.6, 0.6))),
                        1 => boxed(&mut r, 60.0),
                        _ => b.translated(Vec3::new(cell, 0.0, -cell)),
                    };
                    index.set(slot as u32, *b);
                }
                if round % 10 == 0 || boxes.len() < BodyIndex::FEW + 4 {
                    boxes.push(boxed(&mut r, 60.0));
                    assert_eq!(index.push(*boxes.last().unwrap()) as usize, boxes.len() - 1);
                }
                for _ in 0..30 {
                    let at = Vec3::new(r.range(-70.0, 70.0), r.range(-3.0, 3.0), r.range(-70.0, 70.0));
                    let radius = [0.0, r.range(0.0, 3.0), r.range(0.0, 30.0)][(round % 3) as usize];
                    let cube = Aabb::from_center(at, Vec3::ONE * radius);
                    let mut found = Vec::new();
                    index.near(at, radius, &mut found);
                    assert_eq!(found, brute(&boxes, &cube), "within {radius} of {at:?}");
                    // As candidates: every one of them among them, ascending.
                    let (mut candidates, mut scratch) = (Vec::new(), Vec::new());
                    index.candidates(&cube, &mut scratch, |s| candidates.push(s));
                    assert!(candidates.windows(2).all(|w| w[0] < w[1]));
                    assert!(found.iter().all(|s| candidates.contains(s)));
                    let within = |s: u32| boxes[s as usize].distance_to(at) <= radius;
                    let near = (0..boxes.len() as u32).any(within);
                    assert_eq!(index.any(&cube, &mut scratch, within), near);
                    // Every box within the radius of the point is among them.
                    for (i, b) in boxes.iter().enumerate() {
                        if b.distance_to(at) <= radius {
                            assert!(found.contains(&(i as u32)));
                        }
                    }
                    let to = at + Vec3::new(r.range(-9.0, 9.0), r.range(-1.0, 1.0), r.range(-9.0, 9.0));
                    let half = Vec3::ONE * r.range(0.0, 0.5);
                    let mut swept = vec![u32::MAX];
                    index.swept(at, to, half, &mut swept);
                    let sweep = Aabb { min: at.min(to) - half, max: at.max(to) + half };
                    assert_eq!(swept[0], u32::MAX, "appended, not replaced");
                    assert_eq!(&swept[1..], brute(&boxes, &sweep), "swept from {at:?} to {to:?}");
                }
                for region in [
                    Aabb { min: Vec3::ONE * f32::NEG_INFINITY, max: Vec3::ONE * f32::INFINITY },
                    Aabb { min: Vec3::new(-1e30, -1.0, -1e30), max: Vec3::new(1e30, 1.0, 1e30) },
                    Aabb { min: Vec3::new(-0.0, -1.0, -0.0), max: Vec3::new(0.0, 1.0, 0.0) },
                ] {
                    let mut found = Vec::new();
                    index.overlapping(&region, &mut found);
                    assert_eq!(found, brute(&boxes, &region));
                }
            }
            for (i, b) in boxes.iter().enumerate() {
                assert_eq!(index.get(i as u32), *b);
            }
        }
    }
}
