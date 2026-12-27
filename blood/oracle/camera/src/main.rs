#![allow(unused, clippy::all)]
use integra_camera::*;
use integra_kernel::math::{self as k, Aabb, Vec3};
use integra_math::{hash, random::Rng};

struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { self.0.write_u64((if x == 0.0 { 0.0f32 } else { x }).to_bits() as u64) }
    fn v(&mut self, v: Vec3) { self.f(v.x); self.f(v.y); self.f(v.z) }
    fn p(&mut self, p: Placement) { self.v(p.eye); self.v(p.target); self.0.write_u64(p.hide_body as u64) }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}
// Level ground at y 0, solid boxes, thin posts (square, as high as anything goes) and one room at most.
struct World { solid: Vec<Aabb>, thin: Vec<Aabb>, room: Option<Room> }
fn grown(b: &Aabb, r: f32) -> Aabb { let r = Vec3::new(r, r, r); Aabb { min: b.min - r, max: b.max + r } }
fn inside(b: &Aabb, p: Vec3) -> bool { p.x > b.min.x && p.x < b.max.x && p.y > b.min.y && p.y < b.max.y && p.z > b.min.z && p.z < b.max.z }
fn stop(b: Aabb, from: Vec3, dir: Vec3, most: f32) -> f32 {
    if inside(&b, from) { return if dir.dot(b.center() - from) > 0.0 { 0.0 } else { most } }
    match b.ray(from, dir) { Some((enter, _)) if enter >= 0.0 && enter < most => enter, _ => most }
}
impl Surroundings for World {
    fn figure(&self) -> Figure { Figure { reach: 0.92, girth: 0.3, sight: 0.6 } }
    fn sweep(&self, from: Vec3, dir: Vec3, max: f32, radius: f32, thin: bool) -> f32 {
        let mut free = max;
        if dir.y < 0.0 { free = free.min(((from.y - radius) / -dir.y).max(0.0)) }
        for b in &self.solid { free = stop(grown(b, radius), from, dir, free) }
        if thin { for b in &self.thin { free = stop(grown(b, radius), from, dir, free) } }
        free
    }
    fn thin_along(&self, from: Vec3, dir: Vec3, max: f32, radius: f32) -> Vec<(f32, f32)> {
        let mut spans: Vec<(f32, f32)> = self.thin.iter().filter_map(|b| grown(b, radius).ray(from, dir)).filter(|s| s.0 < max).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans
    }
    fn clear_line(&self, from: Vec3, to: Vec3) -> bool {
        from.y >= 0.0 && to.y >= 0.0 && self.solid.iter().all(|b| b.ray(from, to - from).is_none_or(|s| s.0 > 1.0))
    }
    fn blocked(&self, at: Vec3, radius: f32) -> bool {
        at.y < radius || self.solid.iter().chain(&self.thin).any(|b| inside(&grown(b, radius), at))
    }
    fn room(&self, at: Vec3) -> Option<Room> { self.room.clone().filter(|r| inside(&r.bounds, at)) }
    fn doorways(&self, each: &mut dyn FnMut(Doorway)) { if let Some(r) = &self.room { for d in &r.doors { each(*d) } } }
}
fn sized(r: &mut Rng, x: f32, y: f32, z: f32) -> Vec3 { let x = r.range(0.2, x); let y = r.range(0.2, y); let z = r.range(0.2, z); Vec3::new(x, y, z) }
fn place(r: &mut Rng, most: f32, high: f32) -> Vec3 { let x = r.range(-most, most); let y = r.range(0.0, high); let z = r.range(-most, most); Vec3::new(x, y, z) }
fn world(r: &mut Rng) -> World {
    let mut w = World { solid: vec![], thin: vec![], room: None };
    for _ in 0..r.below(6) { let c = place(r, 9.0, 4.0); let half = sized(r, 3.0, 2.0, 3.0); w.solid.push(Aabb::from_center(c, half)) }
    for _ in 0..r.below(5) { let c = place(r, 6.0, 0.1); w.thin.push(Aabb::from_center(c, Vec3::new(0.2, 50.0, 0.2))) }
    if r.below(3) > 0 {
        let c = place(r, 5.0, 0.1); let (x, y, z) = (r.range(2.0, 7.0), r.range(2.5, 6.0), r.range(2.0, 7.0));
        let (way, door, half, lintel) = (r.below(4), r.range(-1.0, 1.0), r.range(0.6, 1.4), r.range(2.0, 2.4));
        // The door's wall is the one at +z, turned `way` quarter turns.
        let turned = |x: f32, y: f32, z: f32| { let (x, z) = if way & 1 == 1 { (z, x) } else { (x, z) }; if way & 2 == 2 { Vec3::new(-x, y, -z) } else { Vec3::new(x, y, z) } };
        let part = |x0: f32, x1: f32, y0: f32, y1: f32, z0: f32, z1: f32| { let (p, q) = (turned(x0, y0, z0), turned(x1, y1, z1)); Aabb { min: Vec3::new(c.x, 0.0, c.z) + p.min(q), max: Vec3::new(c.x, 0.0, c.z) + p.max(q) } };
        w.solid.push(part(-x, -x + 0.3, 0.0, y, -z, z)); w.solid.push(part(x - 0.3, x, 0.0, y, -z, z)); w.solid.push(part(-x, x, 0.0, y, -z, -z + 0.3)); w.solid.push(part(-x, x, y, y + 0.3, -z, z));
        w.solid.push(part(-x, door - half, 0.0, y, z - 0.3, z)); w.solid.push(part(door + half, x, 0.0, y, z - 0.3, z)); w.solid.push(part(door - half, door + half, lintel, y, z - 0.3, z));
        let bounds = part(-x + 0.3, x - 0.3, 0.0, y, -z + 0.3, z - 0.3);
        w.room = Some(Room { bounds, doors: vec![Doorway { opening: part(door - half, door + half, 0.0, lintel, z - 0.3, z), out: turned(0.0, 0.0, 1.0), room: bounds }] });
    }
    w
}
fn ideal(focus: Vec3, yaw: f32, pitch: f32, length: f32) -> (Vec3, Vec3) {
    let aim = Vec3::new(k::sin(yaw) * k::cos(pitch), k::sin(pitch), k::cos(yaw) * k::cos(pitch));
    let target = focus + Vec3::UP * 1.4 - aim.horizontal() * pitch.max(0.0);
    (target - aim * length, target)
}
fn main() {
    let mut r = Rng::seeded(23);
    { let mut h = H::new(); for _ in 0..20_000 {
        let lens = Lens { near: r.range(0.02, 0.3), fov_y: r.range(0.3, 2.0), aspect: r.range(0.5, 2.5) };
        let f = Figure { reach: r.range(0.5, 1.2), girth: r.range(0.1, 0.4), sight: 0.6 };
        let (focus, up) = (place(&mut r, 2.0, 2.0), r.direction());
        let (eye, target) = (place(&mut r, 3.0, 3.0), place(&mut r, 3.0, 3.0));
        h.f(lens.clearance()); h.f(f.distance(focus, Vec3::from_array(up), eye)); h.f(f.coverage(eye, target, &lens, focus, Vec3::from_array(up)));
    } h.done("figures"); }
    let mut h = H::new(); let mut aside = H::new();
    for _ in 0..400 {
        let w = world(&mut r);
        let lens = Lens { near: 0.1, fov_y: r.range(0.8, 1.4), aspect: 16.0 / 9.0 };
        let mut rig = Rig::default();
        let climbing = r.below(4) == 0;
        let up = if climbing { let a = r.range(-3.0, 3.0); Vec3::new(k::sin(a), 0.0, k::cos(a)) } else { Vec3::UP };
        let mut focus = place(&mut r, 6.0, 0.1) + Vec3::UP * (if climbing { 2.0 } else { 0.92 });
        let (mut yaw, mut pitch, mut length) = (r.range(-3.0, 3.0), 0.0, 5.0);
        let (mut motion, mut turn, mut tilt) = (Vec3::ZERO, 0.0, 0.0);
        for frame in 0..160 {
            if r.below(30) == 0 { motion = place(&mut r, 6.0, 0.1); if climbing { motion.y = r.range(-3.0, 5.0) } }
            if r.below(30) == 0 { motion = Vec3::ZERO; turn = 0.0; tilt = 0.0 }
            if r.below(40) == 0 { turn = r.range(-4.0, 4.0); tilt = r.range(-1.0, 1.0) }
            if r.below(60) == 0 { length = r.range(2.0, 7.0) }
            if r.below(200) == 0 { focus = place(&mut r, 6.0, 1.0) + Vec3::UP * 0.5 }
            if r.below(300) == 0 { rig.reset() }
            let dt = match r.below(8) { 0 => 1.0 / 20.0, 1 => 1.0 / 144.0, 2 => 0.0, _ => 1.0 / 60.0 };
            focus = focus + motion * dt; focus.y = focus.y.max(-0.5);
            yaw += turn * dt; pitch = (pitch + tilt * dt).clamp(-1.3, 1.3);
            h.p(rig.update(dt, &w, focus, up, ideal(focus, yaw, pitch, length), &lens));
            if frame % 8 == 0 { aside.p(rig.place(&w, focus, ideal(focus, yaw + 0.7, -pitch, length), &lens)); aside.p(Rig::default().place(&w, focus, ideal(focus, yaw, pitch, length), &lens)) }
        }
    }
    h.done("rigs"); aside.done("asides");
    duels(&mut r);
}

/// Fights filmed: a follower that runs, jumps and is hauled about, a foe that walks, leaps and swings its head, among the
/// walls of a random world, the camera fitted by the rig and told so.
fn duels(r: &mut Rng) {
    use integra_camera::duel::*;
    let mut h = H::new();
    let spec = Spec::default();
    for _ in 0..300 {
        let w = world(r);
        let walls = r.below(3) > 0;
        let picture = Picture {
            aspect: r.range(0.6, 2.4),
            covered: Covered { left: r.range(0.0, 0.1), right: r.range(0.0, 0.1), top: r.range(0.0, 0.1), bottom: r.range(0.0, 0.1) },
        };
        let height = r.range(1.0, 2.2);
        let mut me = Follower::standing(place(r, 6.0, 0.1), height);
        let tall = height * r.range(0.5, 6.0);
        let mut foe = Foe::upright(place(r, 9.0, 0.1), tall, tall * 0.3);
        if r.below(2) == 0 { foe.along = Vec3::new(r.range(-1.0, 1.0) * tall, 0.0, r.range(-1.0, 1.0) * tall) }
        let (mut duel, mut rig) = (Duel::default(), Rig::default());
        duel.begin(Look { yaw: r.range(-3.0, 3.0), pitch: r.range(-0.5, 0.5) });
        let (mut mine, mut its, mut fights, mut held) = (Vec3::ZERO, Vec3::ZERO, true, 0u32);
        let mut keeps: Vec<Keep> = vec![];
        for frame in 0..200u32 {
            if r.below(25) == 0 { let to = place(r, 5.0, 0.1); mine = Vec3::new(to.x, mine.y, to.z) }
            if r.below(40) == 0 && me.footed { mine.y = r.range(4.0, 12.0); me.footed = false }
            if r.below(150) == 0 { me.feet = place(r, 6.0, 2.0) }
            if r.below(25) == 0 { its = place(r, 6.0, 0.1) }
            if r.below(40) == 0 && foe.feet.y <= 0.0 { its.y = r.range(3.0, 11.0) }
            if r.below(70) == 0 { fights = !fights }
            if r.below(50) == 0 { held = r.below(4) }
            if r.below(60) == 0 { keeps = (0..r.below(3)).map(|_| Keep { at: place(r, 6.0, 2.0), radius: 0.5 }).collect() }
            let dt = match r.below(8) { 0 => 1.0 / 20.0, 1 => 1.0 / 144.0, 2 => 0.0, _ => 1.0 / 60.0 };
            mine.y -= 20.0 * dt; its.y -= 20.0 * dt;
            me.feet = me.feet + mine * dt;
            if me.feet.y <= 0.0 { me.feet.y = 0.0; mine.y = 0.0; me.footed = true }
            foe.feet = foe.feet + its * dt;
            if foe.feet.y <= 0.0 { foe.feet.y = 0.0; its.y = 0.0 }
            let swing = k::sin(frame as f32 * 0.25) * 0.05 * tall;
            foe.head = foe.feet + foe.along + Vec3::UP * (0.85 * tall + swing);
            let against = if fights { Some(&foe) } else { None };
            let look = Look { yaw: r.range(-3.0, 3.0), pitch: r.range(-0.6, 0.6) };
            let view = match held { 1 => View::Held(look), 2 => View::Aimed(look), _ => View::Steered };
            if walls { duel.look_round(dt, &spec, &me, against, &w) }
            duel.update(dt, &spec, &picture, &me, against, &keeps, view);
            let focus = me.feet + Vec3::UP * (0.5 * height);
            let shot = duel.camera(focus, duel.look().aim());
            h.v(shot.eye); h.v(shot.target); h.f(shot.fov_y); h.f(duel.engaged()); h.f(duel.look().yaw); h.f(duel.look().pitch);
            if walls {
                let placed = rig.update(dt, &w, focus, Vec3::UP, (shot.eye, shot.target), &Lens { near: 0.05, fov_y: shot.fov_y, aspect: picture.aspect });
                duel.fitted((shot.eye - shot.target).length(), (placed.eye - placed.target).length());
                h.p(placed);
            }
        }
    }
    h.done("duels");
}
