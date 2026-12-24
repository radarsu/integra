use super::*;
use integra_physics::rigid::{Around, Body, Form, Rigid, Rigids, Settings, Turn};
/// What stands still: hulls, and rolling ground if `rolls`.
pub struct Yard { pub hulls: Vec<Hull>, pub rolls: f32 }
pub fn height(x: f32, z: f32, rolls: f32) -> f32 {
    let wave = |a: f32| { let t = a - (a / 8.0).floor() * 8.0; t * (8.0 - t) * 0.0625 };
    (wave(x) + wave(z + x * 0.5)) * rolls
}
impl Around for Yard {
    fn solids(&self, region: &Aabb, out: &mut Vec<Hull>) { out.extend(self.hulls.iter().filter(|h| h.bounds.overlaps(region))) }
    fn ground(&self, at: Vec3, reach: f32) -> Option<(f32, Vec3)> {
        if self.rolls == 0.0 { return None }
        let rise = |x: f32, z: f32| (height(at.x + x, at.z + z, self.rolls) - height(at.x - x, at.z - z, self.rolls)) * 10.0;
        let normal = v(-rise(0.05, 0.0), 1.0, -rise(0.0, 0.05)).normalize_or_zero();
        let apart = (at.y - height(at.x, at.z, self.rolls)) * normal.y;
        (apart < reach).then_some((apart, normal))
    }
}
pub const SETTINGS: Settings = Settings { dt: 1.0 / 60.0, gravity: Vec3::new(0.0, -10.0, 0.0), terminal_speed: 60.0 };
pub fn slab(at: Vec3, half: Vec3) -> Hull { Hull::boxed(Aabb::from_center(at, half)) }
pub fn walls(size: f32) -> Vec<Hull> {
    vec![slab(v(size + 0.5, 5.0, 0.0), v(0.5, 40.0, size + 1.0)), slab(v(-size - 0.5, 5.0, 0.0), v(0.5, 40.0, size + 1.0)),
         slab(v(0.0, 5.0, size + 0.5), v(size + 1.0, 40.0, 0.5)), slab(v(0.0, 5.0, -size - 0.5), v(size + 1.0, 40.0, 0.5))]
}
fn body(h: &mut H, b: &Body) {
    let s = b.state;
    h.v(s.pos); for x in s.turn.into_array() { h.f(x) } h.v(s.vel); h.v(s.spin); h.n(s.still as u64);
    for g in b.grips.0 { h.v(g.at); h.v(g.push) }
    match b.struck { None => h.n(1), Some(s) => { h.v(s.at); h.v(s.normal); h.f(s.speed); h.n(s.body.map_or(0, |b| b as u64 + 2)) } }
}
fn forms(r: &mut Random, n: u64, size: f32) -> Vec<Form> {
    (0..n).map(|k| {
        let half = v(r.range(0.1, size), r.range(0.1, size), r.range(0.1, size));
        let hull = stone(r, half, if k % 3 == 0 { 0 } else { k % 4 });
        let density = r.range(50.0, 2500.0);
        let mut f = Form::of(&hull, density);
        f.friction = r.range(0.0, 1.0);
        f.bounce = if k % 4 == 1 { r.range(0.0, 0.8) } else { 0.0 };
        f.drag = r.range(0.0, 0.2);
        f
    }).collect()
}
fn pile<'a>(r: &mut Random, forms: &'a [Form], n: usize, wide: f32) -> Vec<Body<'a>> {
    (0..n).map(|k| {
        let at = v(r.range(-wide, wide), 1.0 + k as f32 * 0.15, r.range(-wide, wide));
        let turn = Turn::small(within(r, 3.0, 3.0, 3.0));
        let (vel, spin) = (within(r, 6.0, 3.0, 6.0), within(r, 8.0, 8.0, 8.0));
        Body::new(Rigid { turn, vel, spin, ..Rigid::at(at) }, &forms[k % forms.len()])
    }).collect()
}
fn roll(name: &str, seed: u64, n: usize, ticks: usize, yard: impl Fn(&mut Random) -> Yard, wide: f32) {
    let mut r = Random::seeded(seed);
    let forms = forms(&mut r, 12, 0.6);
    let yard = yard(&mut r);
    let mut bodies = pile(&mut r, &forms, n, wide);
    let (mut rigids, mut h) = (Rigids::default(), H::new());
    for tick in 0..ticks {
        rigids.step(&mut bodies, &yard, &SETTINGS);
        if tick % 100 == 99 {
            let b = Aabb::from_center(bodies[tick % n].state.pos, v(1.0, 1.0, 1.0));
            integra_physics::rigid::wake(&mut bodies, &b);
        }
        for b in &bodies { body(&mut h, b) }
    }
    println!("// {} asleep", bodies.iter().filter(|b| b.state.asleep()).count());
    h.done(name);
}
pub fn run() {
    let mut r = Random::seeded(5);
    let mut h = H::new();
    for (k, f) in forms(&mut r, 400, 2.0).iter().enumerate() {
        h.f(f.mass()); h.v(f.middle());
        let s = Rigid { turn: Turn::small(within(&mut r, 4.0, 4.0, 4.0)), ..Rigid::at(within(&mut r, 2.0, 2.0, 2.0)) };
        h.b(f.bounds(&s));
        for _ in 0..8 { let c = within(&mut r, 3.0, 3.0, 3.0); h.n(f.overlaps(&s, &Aabb::from_center(c, v(0.4, 0.4, 0.4))) as u64) }
        let _ = k;
    }
    h.done("forms");
    roll("heap", 21, 150, 500, |r| {
        let mut hulls = vec![slab(v(0.0, -0.5, 0.0), v(20.0, 0.5, 20.0))];
        hulls.extend(walls(3.0));
        for _ in 0..6 { let at = v(r.range(-2.5, 2.5), 0.3, r.range(-2.5, 2.5)); hulls.push(stone(r, v(0.6, 0.6, 0.6), 2).translated(at)) }
        Yard { hulls, rolls: 0.0 }
    }, 2.0);
    roll("hills", 22, 60, 500, |r| {
        let mut hulls = vec![];
        for _ in 0..12 { let at = v(r.range(-10.0, 10.0), 1.0, r.range(-10.0, 10.0)); let half = v(r.range(0.2, 2.0), r.range(0.5, 2.0), r.range(0.2, 2.0)); hulls.push(stone(r, half, 3).translated(at)) }
        Yard { hulls, rolls: 1.0 }
    }, 9.0);
    // Stacks that settle and sleep: the grips and the soft contacts, tick for tick.
    let mut h = H::new();
    let forms = [Form::of(&stone(&mut r, v(0.5, 0.5, 0.5), 0), 500.0), Form::of(&stone(&mut r, v(0.5, 0.25, 0.5), 0), 900.0)];
    let mut bodies: Vec<Body> = (0..36).map(|k| { let at = v((k / 9) as f32 * 1.02, 0.55 + (k % 9) as f32 * 1.0, 0.03 * (k % 3) as f32); Body::new(Rigid::at(at), &forms[k % 2]) }).collect();
    let yard = Yard { hulls: vec![slab(v(0.0, -0.5, 0.0), v(20.0, 0.5, 20.0))], rolls: 0.0 };
    let mut rigids = Rigids::default();
    for _ in 0..500 { rigids.step(&mut bodies, &yard, &SETTINGS); for b in &bodies { body(&mut h, b) } }
    println!("// {} asleep", bodies.iter().filter(|b| b.state.asleep()).count());
    h.done("stacks");
}
