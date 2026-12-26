use integra_kernel::Random;

use super::*;
use crate::reach::{Band, Candidate, Open, Reach, Side, Targets};

/// A long beast facing +Z: head, chest, belly, haunches, tail, and one leg a side.
fn beast() -> Vec<Part> {
    let part = |from: [f32; 3], to: [f32; 3], radius| Part { from: from.into_vec(), to: to.into_vec(), radius };
    vec![
        part([0.0, 0.4, 1.7], [0.0, 0.3, 2.1], 0.4),
        part([0.0, 0.2, 0.5], [0.0, 0.2, 1.2], 0.65),
        part([0.0, 0.1, -0.5], [0.0, 0.1, 0.5], 0.55),
        part([0.0, 0.1, -1.4], [0.0, 0.1, -0.7], 0.6),
        part([0.0, 0.5, -3.4], [0.0, 0.2, -2.0], 0.2),
        part([0.45, -1.0, 0.9], [0.45, 0.0, 0.9], 0.2),
        part([-0.45, -1.0, 0.9], [-0.45, 0.0, 0.9], 0.2),
    ]
}

trait IntoVec {
    fn into_vec(self) -> Vec3;
}

impl IntoVec for [f32; 3] {
    fn into_vec(self) -> Vec3 {
        Vec3::from_array(self)
    }
}

fn facing(r: &mut Random) -> Vec3 {
    Vec3::new(r.range(-1.0, 1.0), 0.0, r.range(-1.0, 1.0)).normalize_or(Vec3::new(0.0, 0.0, 1.0))
}

fn somewhere(r: &mut Random, far: f32) -> Vec3 {
    Vec3::new(r.range(-far, far), r.range(-1.5, 2.5), r.range(-far, far))
}

#[test]
fn a_frame_carries_the_axes_a_model_is_drawn_in() {
    let frame = Frame { origin: Vec3::new(5.0, 1.0, -2.0), facing: Vec3::new(1.0, 0.0, 0.0) };
    // Facing +X, ahead of it is +X and its left is −Z.
    let ahead = frame.place(Vec3::new(0.0, 0.0, 2.0));
    let left = frame.place(Vec3::new(2.0, 0.0, 0.0));
    assert_eq!((ahead, left), (Vec3::new(7.0, 1.0, -2.0), Vec3::new(5.0, 1.0, -4.0)));
    let mut r = Random::seeded(1);
    for _ in 0..200 {
        let frame = Frame { origin: somewhere(&mut r, 50.0), facing: facing(&mut r) };
        let p = somewhere(&mut r, 3.0);
        assert!((frame.local(frame.place(p)) - p).length() < 1e-4);
    }
}

#[test]
fn an_extent_holds_every_pose_whichever_way_it_faces() {
    let parts = beast();
    let extent = Extent::of(&parts);
    let mut r = Random::seeded(2);
    for _ in 0..200 {
        let frame = Frame { origin: somewhere(&mut r, 90.0), facing: facing(&mut r) };
        let (held, body) = (extent.around(frame.origin), Compound::new(&parts).placed(&frame).bounds());
        assert!(held.min.x <= body.min.x && held.min.y <= body.min.y + 1e-3 && held.min.z <= body.min.z);
        assert!(held.max.x >= body.max.x && held.max.y >= body.max.y - 1e-3 && held.max.z >= body.max.z);
    }
}

#[test]
fn between_two_poses_a_part_is_between_its_places() {
    let (stand, mut rear) = (beast(), beast());
    for p in &mut rear {
        p.from.y += 1.0;
        p.to.y += 1.0;
        p.radius += 0.1;
    }
    let half = Compound::blend([(0.5, &stand[..]), (0.0, &[][..]), (0.5, &rear[..])]);
    for ((p, a), b) in half.parts().iter().zip(&stand).zip(&rear) {
        assert!((p.from.y - (a.from.y + b.from.y) * 0.5).abs() < 1e-5);
        assert!((p.radius - (a.radius + 0.05)).abs() < 1e-5);
    }
    assert_eq!(Compound::blend([(1.0, &stand[..])]), Compound::new(&stand));
}

#[test]
fn moved_onto_someone_it_touches_them_and_moved_off_it_does_not() {
    let (body, on) = (Compound::new(&beast()), Vec3::new(8.0, 0.0, 0.0));
    let who = Upright::within(on, Vec3::new(0.35, 0.9, 0.35));
    assert!(body.contact(&who).is_none() && body.translated(on).contact(&who).is_some());
    assert!(body.translated(on).translated(-on).contact(&who).is_none());
}

/// Wherever someone stands in its outline, the way out leaves them clear of every part, is over the
/// ground alone, and is as short as the line drawn tight round what is at their height allows.
#[test]
fn the_way_out_clears_every_part_and_is_the_shortest_out_of_the_line_round_them() {
    let mut r = Random::seeded(3);
    let (mut inside, mut outside) = (0, 0);
    let (mut longer, mut shorter) = (0.0f32, 0.0f32);
    for _ in 0..4000 {
        let frame = Frame { origin: Vec3::new(r.range(-9.0, 9.0), 1.15, r.range(-9.0, 9.0)), facing: facing(&mut r) };
        let body = Compound::new(&beast()).placed(&frame);
        let centre = frame.origin + Vec3::new(r.range(-3.5, 3.5), r.range(-0.3, 1.6), r.range(-3.5, 3.5));
        let who = Upright::within(centre, Vec3::new(0.35, 0.9, 0.35));
        let out = body.way_out(&who, centre - frame.origin);
        let touch = body.contact(&who);
        // How far each way everything within their reach goes, point by point along every part.
        let points: Vec<(Vec3, f32)> = body
            .parts()
            .iter()
            .flat_map(|p| (0..=60).map(|k| (p.from.lerp(p.to, k as f32 / 60.0) - centre, p.radius + who.radius)))
            .filter_map(|(at, sum)| {
                let over = (at.y.abs() - who.reach).max(0.0);
                (over < sum).then(|| (at.horizontal(), (sum * sum - over * over).sqrt()))
            })
            .collect();
        let least = (0..360)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 360.0;
                let way = Vec3::new(integra_kernel::math::cos(a), 0.0, integra_kernel::math::sin(a));
                points.iter().map(|(at, round)| at.dot(way) + round).fold(f32::NEG_INFINITY, f32::max)
            })
            .fold(f32::INFINITY, f32::min);
        if out == Vec3::ZERO {
            outside += 1;
            assert!(touch.is_none_or(|o| o.depth < 2e-3) && least < 0.02, "still in it: {touch:?}, {least}");
            continue;
        }
        inside += 1;
        assert_eq!(out.y, 0.0);
        let clear = Upright { centre: centre + out, ..who };
        assert!(body.contact(&clear).is_none_or(|o| o.depth < 2e-3), "left in it: {touch:?} {out:?}");
        assert_eq!(body.way_out(&clear, out), Vec3::ZERO, "out is out");
        longer = longer.max(out.length() - least);
        shorter = shorter.max(least - out.length());
    }
    assert!(inside > 400 && outside > 400, "{inside} {outside}");
    assert!(longer < 0.08 && shorter < 0.02, "{longer} m longer than the shortest, {shorter} m shorter");
}

/// A ball's flight meets it where small steps along the flight first find it in the ball's reach.
#[test]
fn a_ball_in_flight_meets_what_small_steps_along_it_find() {
    let mut r = Random::seeded(4);
    let (mut met, mut missed) = (0, 0);
    for _ in 0..3000 {
        let frame = Frame { origin: somewhere(&mut r, 4.0), facing: facing(&mut r) };
        let body = Compound::new(&beast()).placed(&frame);
        let (from, to, radius) = (somewhere(&mut r, 7.0), somewhere(&mut r, 7.0), r.range(0.02, 0.4));
        let steps = 4000;
        let near = |k: usize| body.distance_to(from + (to - from) * (k as f32 / steps as f32));
        let first = (0..=steps).find(|&k| near(k) <= radius);
        match (body.sweep(from, to, radius), first) {
            (Some(m), Some(k)) => {
                met += 1;
                assert!((m.share - k as f32 / steps as f32).abs() < 4e-3, "{m:?} against step {k}");
                let at = from + (to - from) * m.share;
                assert!((m.normal.length() - 1.0).abs() < 1e-3);
                assert!(m.share == 0.0 || ((m.point - at).length() - radius).abs() < 5e-3);
            }
            (None, None) => missed += 1,
            // A graze: met or missed by a hair.
            (m, k) => {
                let nearest = (0..=steps).map(near).fold(f32::INFINITY, f32::min);
                assert!((nearest - radius).abs() < 2e-3, "{m:?} {k:?}, nearest {nearest}");
            }
        }
    }
    assert!(met > 300 && missed > 500, "{met} {missed}");
}

#[test]
fn a_line_crosses_what_it_passes_through_but_for_its_ends_and_a_graze() {
    let body = Compound::new(&beast());
    let line = |z: f32, y: f32| Segment::new(Vec3::new(-5.0, y, z), Vec3::new(5.0, y, z), 0.05, 0.0);
    assert!(body.crosses(&line(0.0, 0.1)), "through its belly");
    assert!(!body.crosses(&line(0.0, -0.9)), "under it");
    assert!(!body.crosses(&line(5.0, 0.1)), "ahead of it");
    let graze = |least| Segment::new(Vec3::new(-5.0, 0.649, 0.0), Vec3::new(5.0, 0.649, 0.0), 0.05, least);
    assert!(body.crosses(&graze(0.0)) && !body.crosses(&graze(0.2)), "over its back by a hair");
    let ends_in = Segment::new(Vec3::new(5.0, 0.1, 0.0), Vec3::new(0.54, 0.1, 0.0), 0.05, 0.0);
    assert!(!body.crosses(&ends_in), "a line to its flank is not behind it");
}

#[test]
fn a_strike_meets_the_haunch_where_there_is_one_and_nothing_where_there_is_none() {
    let (centre, half) = (Vec3::new(0.0, 1.15, 0.0), Vec3::new(1.2, 1.15, 1.2));
    let frame = Frame { origin: centre, facing: Vec3::new(0.0, 0.0, 1.0) };
    let body = Compound::new(&beast()).placed(&frame);
    let targets = Targets::of([(Candidate { key: 1u32, centre, half, aim: centre }, Some(body))]);
    let own = Vec3::new(0.35, 0.9, 0.35);
    // A blade's reach from someone facing `way`, 1.6 m long.
    let cut = |x: f32, z: f32, way: Vec3| {
        let apex = Vec3::new(x, 0.9, z);
        let shape = Reach::Sector { apex, half: own, facing: way, radius: 1.6, spread: 0.7, height: 1.5, eye: apex };
        targets.reach(&shape, &Open).first().map(|(_, gap)| *gap)
    };
    let left = Vec3::new(-1.0, 0.0, 0.0);
    // Beside its haunch, 1.8 m behind its middle: a blade there lands.
    let haunch = cut(1.6, -1.3, left).expect("its haunch is there");
    assert!((haunch - (1.6 - 0.6 + 0.35)).abs() < 0.02, "{haunch}");
    // A box round its middle would have been struck here, 2.1 m from its flank's middle line.
    assert_eq!(cut(2.4, 0.0, left), None);
    // Turned away from it.
    assert_eq!(cut(1.6, -1.3, -left), None);
    // Its middle is out of the blade's sector, its head in it.
    assert!(cut(0.9, 2.3, left).is_some());
}

/// Every shape holds the parts that a cloud of points in them says it does.
#[test]
fn every_shape_holds_a_part_where_points_in_it_are() {
    let mut r = Random::seeded(5);
    let (centre, half) = (Vec3::new(0.0, 1.15, 0.0), Vec3::new(1.2, 1.15, 1.2));
    let body = Compound::new(&beast()).placed(&Frame { origin: centre, facing: facing(&mut r) });
    // Points all through its parts.
    let cloud: Vec<(usize, Vec3)> = (0..6000)
        .map(|k| {
            let i = k % body.parts().len();
            let p = body.parts()[i];
            let out = Vec3::new(r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0)).normalize_or(Vec3::UP);
            (i, p.from.lerp(p.to, r.range(0.0, 1.0)) + out * (p.radius * r.range(0.0, 1.0)))
        })
        .collect();
    let high = Band::Meets { low: -0.4, high: 0.6 };
    let (mut held, mut missed) = (0, 0);
    for _ in 0..3000 {
        let at = Vec3::new(r.range(-6.0, 6.0), r.range(0.0, 2.5), r.range(-6.0, 6.0));
        let (way, radius) = (facing(&mut r), r.range(0.3, 2.5));
        let to = at + way * r.range(0.5, 4.0);
        let shapes: [(Reach, Box<dyn Fn(Vec3) -> bool>); 4] = [
            (Reach::Ball { centre: at, radius, eye: at }, Box::new(move |p| (p - at).length() <= radius)),
            (
                Reach::Disc { centre: at, radius, band: Band::ANY, side: Side::Box, eye: at },
                Box::new(move |p| (p - at).horizontal().length() <= radius),
            ),
            (
                Reach::Capsule { from: at, to, radius },
                Box::new(move |p| (p - closest_on_segment(at, to, p).0).length() <= radius),
            ),
            (
                Reach::Sector {
                    apex: at,
                    // Struck by a point: reached to a part's very side.
                    half: Vec3::ZERO,
                    facing: way,
                    radius,
                    spread: 0.8,
                    height: 50.0,
                    eye: at,
                },
                Box::new(move |p| {
                    let to = (p - at).horizontal();
                    to.length() <= radius && to.normalize_or_zero().dot(way) >= integra_kernel::math::cos(0.8)
                }),
            ),
        ];
        for (shape, inside) in shapes {
            let found = cloud.iter().any(|(_, p)| inside(*p));
            let answer = shape.holds_parts(centre, half, &body);
            if found {
                held += 1;
                assert!(answer.is_some(), "{shape:?} misses a part a point of which it holds");
            } else if answer.is_none() {
                missed += 1;
            }
        }
        // A band holds only the parts at its heights.
        let low = Reach::Strip { from: at, to, radius, band: high, side: Side::Box };
        if let Some(h) = low.holds_parts(centre, half, &body) {
            assert!(h.at.y - 0.66 <= at.y + 0.6 + 1e-3 && h.at.y + 1.7 >= at.y - 0.4);
        }
    }
    assert!(held > 2000 && missed > 1000, "{held} {missed}");
}

#[test]
fn a_part_fitted_to_a_cloud_of_points_is_the_one_they_were_drawn_from() {
    let mut r = Random::seeded(6);
    let drawn = Part { from: Vec3::new(1.0, 0.5, -1.0), to: Vec3::new(1.4, 1.1, 1.2), radius: 0.4 };
    let points: Vec<Vec3> = (0..4000)
        .map(|_| {
            let out = Vec3::new(r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0)).normalize_or(Vec3::UP);
            // On its surface.
            let t = r.range(-0.2, 1.2);
            let on = drawn.from.lerp(drawn.to, t.clamp(0.0, 1.0));
            let along = (drawn.to - drawn.from).normalize_or_zero();
            let out = if (0.0..=1.0).contains(&t) { (out - along * out.dot(along)).normalize_or(out) } else { out };
            on + out * drawn.radius
        })
        .collect();
    let fitted = fit(&points, 0.95);
    let ends = (fitted.from - drawn.from).length().min((fitted.to - drawn.from).length());
    assert!(ends < 0.2 && (fitted.radius - drawn.radius).abs() < 0.08, "{fitted:?}");
    let good = Compound::new(&[drawn]).coverage(&points, 0.1);
    assert!(good.sticks_out < 0.01 && good.empty < 0.05, "{good:?}");
    let small = Compound::new(&[Part { radius: 0.2, ..drawn }]).coverage(&points, 0.1);
    assert!(small.outside > 0.95 && (small.sticks_out - 0.2).abs() < 0.02, "{small:?}");
}

/// The same bits on every target: this number is checked where the rules run in a browser too.
#[test]
fn its_answers_are_these_bits() {
    let mut r = Random::seeded(7);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |v: f32| hash = (hash ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3);
    for _ in 0..500 {
        let frame = Frame { origin: somewhere(&mut r, 20.0), facing: facing(&mut r) };
        let body = Compound::blend([(0.3, &beast()[..]), (0.7, &beast()[..5])]).placed(&frame);
        let who = Upright::within(frame.origin + somewhere(&mut r, 3.0), Vec3::new(0.35, 0.9, 0.35));
        let out = body.way_out(&who, who.centre - frame.origin);
        let met = body.sweep(who.centre, frame.origin, 0.2).map_or(-1.0, |m| m.share);
        [out.x, out.z, met, body.distance_to(who.centre)].into_iter().for_each(&mut mix);
    }
    assert_eq!(hash, 0x209c_95b6_6145_c9ba, "{hash:#x}");
}
