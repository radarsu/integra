//! Compound bodies: a beast between two poses, met, struck, thrown at, looked past and fitted.
use super::*;
use integra_spatial::compound::{Upright, fit};

fn part(from: [f32; 3], to: [f32; 3], radius: f32) -> Part { Part { from: Vec3::from_array(from), to: Vec3::from_array(to), radius } }
/// A long beast facing +Z, standing: head, chest, belly, haunches, tail, and one leg a side.
pub fn beast() -> Vec<Part> {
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
/// It, reared: its fore up in the air, its legs out before it, no tail to speak of.
pub fn reared() -> Vec<Part> {
    vec![
        part([0.0, 2.4, 0.6], [0.0, 2.6, 1.0], 0.4),
        part([0.0, 1.1, 0.1], [0.0, 1.9, 0.5], 0.65),
        part([0.0, 0.3, -0.7], [0.0, 1.0, -0.1], 0.55),
        part([0.0, 0.0, -1.3], [0.0, 0.2, -0.9], 0.6),
        part([0.0, -0.8, -2.6], [0.0, -0.4, -1.6], 0.0),
        part([0.45, 1.2, 1.1], [0.45, 1.7, 0.5], 0.2),
    ]
}
fn turn(r: &mut Random) -> Vec3 { let d = within(r, 1.0, 0.0, 1.0).normalize_or_zero(); if d == Vec3::ZERO { v(1.0, 0.0, 0.0) } else { d } }
fn posed(r: &mut Random) -> (Frame, Compound) {
    let frame = Frame { origin: within(r, 20.0, 1.0, 20.0), facing: turn(r) };
    let share = r.range(-0.3, 1.3).clamp(0.0, 1.0);
    (frame, Compound::blend([(1.0 - share, &beast()[..]), (share, &reared()[..])]).placed(&frame))
}

pub fn run() {
    let mut r = Random::seeded(3);
    { let mut h = H::new(); for k in 0..60_000u64 {
        let (frame, body) = posed(&mut r);
        h.b(body.bounds());
        let who = Upright::within(frame.origin + within(&mut r, 3.5, 2.5, 3.5), v(0.35, 0.9, 0.35));
        let who = if k % 4 == 0 { who.taller(1.0) } else { who };
        let out = body.way_out(&who, within(&mut r, 1.0, 0.0, 1.0)); h.v(out);
        match body.contact(&who) { None => h.n(1), Some(o) => { h.n(o.part as u64); h.f(o.depth); h.v(o.normal) } }
        match body.translated(out).contact(&who) { None => h.n(1), Some(o) => { h.n(o.part as u64); h.f(o.depth); h.v(o.normal) } }
        let near = body.nearest(who.centre).unwrap(); h.n(near.part as u64); h.v(near.point); h.v(near.normal); h.f(near.distance); h.f(body.distance_to(who.centre));
        let from = frame.origin + within(&mut r, 6.0, 3.0, 6.0); let to = frame.origin + within(&mut r, 6.0, 3.0, 6.0);
        match body.sweep(from, to, r.range(0.0, 0.4)) { None => h.n(1), Some(m) => { h.f(m.share); h.n(m.part as u64); h.v(m.point); h.v(m.normal) } }
        h.n(body.crosses(&Segment::new(from, to, 0.05, if k % 2 == 0 { 0.0 } else { 0.4 })) as u64);
        h.v(frame.local(from));
    } h.done("compounds"); }
    { let mut h = H::new(); for k in 0..60_000u64 {
        let facing = turn(&mut r); let body = Compound::new(&if k % 3 == 0 { reared() } else { beast() }).placed(&Frame { origin: v(0.0, 1.15, 0.0), facing });
        let reach = shape(&mut r, k);
        match reach.holds_parts(v(0.0, 1.15, 0.0), v(1.2, 1.15, 1.2), &body) { None => h.n(1), Some(held) => { h.v(held.from); h.v(held.at); h.f(held.gap) } }
        h.f(reach::gap_to_parts(facing * 4.0, v(0.35, 0.9, 0.35), &body));
    } h.done("held parts"); }
    { let mut h = H::new(); let wall = |a: Vec3, b: Vec3| !(a.z < 1.0 && b.z > 1.0);
        for round in 0..200u64 {
            let struck: Vec<_> = bodies(&mut r, 30).into_iter().enumerate().map(|(i, c)| {
                let facing = turn(&mut r);
                (c, (i % 3 == 0).then(|| Compound::new(&if i % 2 == 0 { beast() } else { vec![] }).placed(&Frame { origin: c.centre, facing })))
            }).collect();
            let targets = Targets::of(struck);
            for k in 0..200u64 { let shapes: Vec<Reach> = (0..1 + k % 3).map(|i| shape(&mut r, round + k + i * 3)).collect();
                for (key, d) in targets.reach_any(&shapes, |c| c.key % 13 != 0, &wall) { h.n(key as u64); h.f(d) } }
        } h.done("bodies struck"); }
    { let mut h = H::new(); for k in 0..30u64 {
        let (_, body) = posed(&mut r);
        let points: Vec<Vec3> = (0..600u64).map(|i| { let p = body.parts()[(i % body.parts().len() as u64) as usize]; p.from.lerp(p.to, r.range(0.0, 1.0)) + within(&mut r, 1.0, 1.0, 1.0).normalize_or_zero() * p.radius }).collect();
        let one = fit(&points, 0.8 + k as f32 * 0.006); h.v(one.from); h.v(one.to); h.f(one.radius);
        for c in [body.coverage(&points, 0.1), Compound::new(&[one]).coverage(&points, 0.2)] { h.f(c.outside); h.f(c.far_outside); h.f(c.sticks_out); h.f(c.sticks_out_95); h.f(c.empty) }
        let extent = Extent::of(beast().iter().chain(&reared())); h.b(extent.around(one.middle()));
    } h.done("fitted"); }
}
