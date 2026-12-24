//! Sweeps over the parts motion is made of: limbs, legs, chains, inertia and the reference body.
use crate::{Hashed, line, quat, vector};
use integra_math::hash::Fnv64;
use integra_math::random::Rng;
use integra_model::anim::{Body, Sample, anatomy, chain, humanoid, ik, inertia::Inertia, legs};
use integra_model::math::{Quat, Rigid, V3};
use integra_model::pose::Pose;

pub fn ik(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(11);
    for i in 0..20_000 {
        let (a, b, c) = (vector(r), vector(r), vector(r));
        let (target, pole) = (vector(r) * [1.0, 3.0, 0.1][i % 3], vector(r));
        let (upper, lower) = ik::two_bone(a, b, c, target, pole);
        h.q(upper);
        h.q(lower);
        let (middle, end) = ik::two_bone_joints(a, target, r.range(0.1, 1.0), r.range(0.1, 1.0), pole);
        h.v(middle);
        h.v(end);
    }
    line(kind, "two_bone", h);
}

pub fn legs(kind: &str) {
    use legs::Pattern;
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(12);
    let patterns = [Pattern::WALK, Pattern::TROT, Pattern::PACE, Pattern::GALLOP, Pattern::ROTARY, Pattern::BOUND, Pattern::TRIPOD, Pattern::WAVE];
    let mut stride = legs::Stride::default();
    let mut trail = legs::Trail::default();
    let mut head = V3::ZERO;
    for i in 0..8_000 {
        let pattern = patterns[i % 8].mix(&patterns[i / 8 % 8], r.unit());
        pattern.strikes.iter().for_each(|x| h.f(*x));
        stride.advance(r.range(-0.1, 0.4), r.range(0.5, 2.0));
        h.f(stride.phase);
        (0..pattern.legs).for_each(|leg| h.write_u64(stride.passed(pattern.strikes[leg]) as u64));
        let (s, length, lift) = (r.range(-1.5, 2.5), r.range(0.2, 2.0), r.range(0.05, 0.4));
        let (ahead, up, planted) = legs::step(s, pattern.duty, length, lift);
        let swung = legs::swing(s, pattern.duty, length, lift, r.range(0.0, 0.3), r.range(0.0, 0.3));
        [ahead, up, planted, swung.0, swung.1, swung.2, swung.3].iter().for_each(|x| h.f(*x));
        let mut feet = [V3::ZERO; 6];
        let mut down = [0.0; 6];
        (feet.iter_mut().zip(&mut down)).for_each(|(f, d)| (*f, *d) = (vector(r), r.unit()));
        let (sx, sz) = (r.range(-1.0, 1.0), r.range(-1.0, 1.0));
        let n = 1 + i % 6;
        let lean = legs::plant(&mut feet[..n], &down[..n], |x, z| sx * x + sz * z * z);
        feet.iter().for_each(|f| h.v(*f));
        [lean.up, lean.pitch, lean.roll].iter().for_each(|x| h.f(*x));
        head += vector(r) * 0.1;
        trail.lay(head, 0.04, 1.5);
        h.v(trail.at(r.range(-0.2, 2.0)).unwrap());
        h.write_u64(trail.points.len() as u64);
    }
    line(kind, "legs", h);
}

pub fn chain(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(13);
    let mut springs = chain::Springs::<4>::default();
    let (mut laid, mut frames) = (Vec::new(), Vec::new());
    for _ in 0..2_000 {
        let mut joints: Vec<V3> = vec![vector(r)];
        let lengths: Vec<f32> = (0..5).map(|_| r.range(0.1, 0.5)).collect();
        for l in &lengths {
            joints.push(*joints.last().unwrap() + vector(r).normalize_or(V3::Y) * *l);
        }
        let mut turned = joints.clone();
        let mut turns = [Quat::IDENTITY; 5];
        let target = vector(r) * 1.5;
        h.f(chain::fabrik(&mut joints, &lengths, target, 8, 1e-3));
        h.f(chain::ccd(&mut turned, &mut turns, target, 6, r.range(0.1, 1.0), 1e-3));
        joints.iter().chain(&turned).for_each(|p| h.v(*p));
        turns.iter().for_each(|q| h.q(*q));
        chain::look(&mut turns, &[0.1, 0.2, 0.0, 0.3, 0.5], V3::Z, vector(r), r.range(0.2, 2.0), r.range(-0.2, 1.2));
        turns.iter().for_each(|q| h.q(*q));
        let spec = chain::SpringSpec {
            frequency: r.range(0.5, 5.0), damping: r.range(0.1, 1.2), falloff: r.range(0.8, 1.4), limit: r.range(0.2, 1.0),
            along: vector(r).normalize(), length: r.range(0.0, 1.0),
        };
        springs.kick((r.unit() * 4.0) as usize, vector(r));
        springs.update(r.range(-0.01, 0.12), vector(r) * 9.0, vector(r) * 4.0, &spec);
        springs.apply(&mut turns, 0.8);
        springs.apply_relative(&mut turns, 0.3);
        turns.iter().for_each(|q| h.q(*q));
        h.write_u64(springs.settled() as u64);
        chain::lay(&joints, &lengths[..4], &mut laid);
        laid.iter().for_each(|p| h.v(*p));
        chain::frames(&laid, V3::Y, 0.2, &mut frames);
        frames.iter().for_each(|(t, u)| (h.v(*t), h.v(*u)).0);
        h.q(chain::frame(vector(r), vector(r)));
    }
    line(kind, "chain", h);
}

pub fn wandering(r: &mut Rng, pose: &mut Pose) {
    for q in &mut pose.rotations {
        *q = (Quat::from_scaled_axis(vector(r) * 0.05) * *q).normalize();
    }
    pose.root_offset += vector(r) * 0.01;
}

pub fn inertia(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(14);
    let mut inertia = Inertia::default();
    let mut pose = Pose { rotations: (0..25).map(|_| quat(r)).collect(), root_offset: V3::ZERO };
    let mut lie = Rigid::IDENTITY;
    for i in 0..3_000 {
        let dt = r.range(0.004, 0.04);
        if i % 37 == 5 {
            pose.rotations.iter_mut().for_each(|q| *q = q.nlerp(quat(r), 0.7));
            pose.root_offset = vector(r);
            lie = Rigid::new(quat(r), vector(r));
            let mask: Vec<bool> = (0..25).map(|_| r.unit() < 0.4).collect();
            inertia.start(&pose, &lie, r.range(0.0, 0.6), (i % 3 == 0).then_some(&mask[..]), dt);
        }
        if i % 1009 == 1008 {
            inertia.reset();
        }
        wandering(r, &mut pose);
        let (mut shown, mut lying) = (pose.clone(), lie);
        inertia.apply(&mut shown, &mut lying, dt);
        shown.rotations.iter().for_each(|q| h.q(*q));
        h.v(shown.root_offset);
        h.q(lying.rotation);
        h.v(lying.translation);
        h.write_u64(inertia.blending() as u64);
    }
    line(kind, "inertia", h);
}

pub fn body(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(15);
    let body = Body::standard();
    for i in 0..humanoid::BONE_COUNT {
        [body.offsets[i], body.centre[i], body.axis[i]].iter().for_each(|p| h.v(*p));
        [body.mass[i], body.gyration[i][0], body.gyration[i][1]].iter().for_each(|x| h.f(*x));
    }
    [body.leg, body.ankle, body.sole[0], body.sole[1], body.sole[2]].iter().for_each(|x| h.f(*x));
    for i in 0..2_000 {
        let mut s = Sample::default();
        for q in &mut s.rotations {
            *q = Quat::from_scaled_axis(vector(r) * 0.9);
        }
        s.root = vector(r) * 0.3;
        let posed = body.pose(&s);
        posed.joints.iter().for_each(|p| h.v(*p));
        posed.globals.iter().for_each(|q| h.q(*q));
        h.v(posed.com);
        body.inertia(&posed).iter().flatten().for_each(|x| h.f(*x));
        let feet = [i % 3 != 0, i % 5 != 0];
        h.f(body.support_gap(&posed, feet).unwrap_or(-9.0));
        h.v(body.support_step(&posed, feet, vector(r)).unwrap_or(V3::ZERO));
        body.sole(&posed, i % 2).iter().for_each(|p| h.v(*p));
        let before = posed;
        anatomy::hinge(&body, &mut s, r.unit());
        s.rotations.iter().for_each(|q| h.q(*q));
        h.v(body.angular_momentum(&before, &body.pose(&s), 0.02));
    }
    line(kind, "body", h);
}
