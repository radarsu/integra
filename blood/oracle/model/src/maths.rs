use integra_math::{hash::Fnv64, random::Rng};
use integra_model::math::{Quat, Rigid, SoaQuat, V3};

pub fn f(h: &mut Fnv64, x: f32) {
    h.write_u64(if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() as u64 });
}
pub fn v(h: &mut Fnv64, p: V3) {
    p.to_array().into_iter().for_each(|x| f(h, x));
}
pub fn q(h: &mut Fnv64, q: Quat) {
    [q.x, q.y, q.z, q.w].into_iter().for_each(|x| f(h, x));
}
pub fn vector(r: &mut Rng) -> V3 {
    let x = r.range(-1.0, 1.0);
    let y = r.range(-1.0, 1.0);
    V3::new(x, y, r.range(-1.0, 1.0))
}
pub fn quat(r: &mut Rng) -> Quat {
    let p = vector(r);
    Quat { x: p.x, y: p.y, z: p.z, w: r.range(-1.0, 1.0) }
}

pub fn hash() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(5);
    for i in 0..60_000 {
        let scale = [1.0f32, 1e-3, 1e-7, 40.0, 1e19][i % 5];
        let raw = quat(r);
        let a = raw.normalize();
        let b = match i % 4 {
            0 => Quat { x: -a.x, y: -a.y, z: -a.z, w: -a.w },
            1 => a.nlerp(quat(r).normalize(), 0.01),
            _ => quat(r).normalize(),
        };
        // Angles past 2^29 are the C library's own (and mean nothing).
        let turn = scale.min(1000.0);
        let angle = r.range(-9.0, 9.0) * turn;
        let (p, axis) = (vector(r) * scale, vector(r).normalize_or(V3::Y));
        let t = r.range(-2.5, 2.5);
        let small = p * (turn / scale);
        for x in [
            a,
            Quat::from_axis_angle(axis, angle),
            Quat::from_euler(angle, t, small.x),
            a * b,
            raw * b,
            a.nlerp(b, t),
            a.slerp(b, t.abs() * 0.4),
            a.scale(t),
            a.nlerp(Quat::IDENTITY, 0.999).scale(t),
            a.twist(axis),
            Quat::from_scaled_axis(small),
            Quat::from_rotation_arc(p, vector(r)),
            Quat::from_rotation_arc(p, (-p + vector(r) * (scale * 1e-4)) * 0.7),
            Quat::from_rotation_arc(p, -p),
        ] {
            q(&mut h, x);
        }
        f(&mut h, a.angle());
        v(&mut h, a.to_scaled_axis());
        v(&mut h, raw.to_scaled_axis());
        v(&mut h, a.rotate(p));
        let rigid = Rigid::new(a, p);
        for x in [rigid.inverse(), rigid.then(&Rigid::new(b, axis))].iter().flat_map(Rigid::to_array) {
            f(&mut h, x);
        }
        rigid.to_cols().into_iter().flatten().for_each(|x| f(&mut h, x));
        let (mut s, mut o) = (SoaQuat::IDENTITY, SoaQuat::IDENTITY);
        for (lane, (x, y)) in [(a, b), (b, a), (raw, a), (Quat { w: 0.0, ..Quat::IDENTITY }, b)].into_iter().enumerate() {
            s.set(lane, x);
            o.set(lane, y);
        }
        let blend = s.nlerp(&o, if i % 7 == 0 { 0.0 } else { t });
        (0..4).for_each(|lane| q(&mut h, blend.get(lane)));
    }
    // Along the axes, opposed all but exactly, over the whole range of magnitudes.
    for i in 0..60_000u64 {
        let word = r.next_u64();
        let float = |word: u64| f32::from_bits((word as u32 & 0x3fff_ffff) + 0x2000_0000 - ((i % 3) as u32 * 0x0800_0000));
        let mut from = [0.0; 3];
        let mut to = [0.0; 3];
        let k = i as usize % 3;
        (from[k], to[k]) = (float(word), -float(word >> 32));
        to[(k + 1 + (word >> 63) as usize) % 3] = float(r.next_u64()) * 1e-18;
        q(&mut h, Quat::from_rotation_arc(from.into(), to.into()));
    }
    h.finish()
}
