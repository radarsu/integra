use super::*;
use integra_kernel::EntityId;
use integra_physics::{climb::*, unstuck::*, *};
use crate::rigid::height;
/// Rolling ground, with a trunk on it.
pub struct Hills(pub f32);
const TRUNK: Cylinder = Cylinder { item: 7, x: 2.0, y: 0.0, z: -3.0, radius: 0.5, height: 6.0 };
impl Hills {
    fn slope(&self, x: f32, z: f32) -> (f32, f32) {
        ((height(x + 0.05, z, self.0) - height(x - 0.05, z, self.0)) * 10.0, (height(x, z + 0.05, self.0) - height(x, z - 0.05, self.0)) * 10.0)
    }
}
impl CharacterTerrain for Hills {
    fn height(&self, x: f32, z: f32) -> f32 { height(x, z, self.0) }
    fn blocks(&self, before: Vec3, body: &Body) -> bool { slope_blocks(body, before, height(before.x, before.z, self.0), height(body.pos.x, body.pos.z, self.0), 1.0, 0.05) }
    fn rising(&self, body: &Body) -> Option<Vec3> {
        let (x, z) = self.slope(body.pos.x, body.pos.z);
        (x * x + z * z > 1.0).then(|| v(x, 0.0, z).normalize_or_zero())
    }
    fn constrain(&self, body: &mut Body) { keep_inside(body, [-11.0, -11.0, 11.0, 11.0]); resolve_cylinder(body, &TRUNK, 0.4, 0.0); }
    fn stand(&self, body: &mut Body, was_grounded: bool, gravity: f32) {
        let support = Support { height: height(body.pos.x, body.pos.z, self.0), gradient: self.slope(body.pos.x, body.pos.z), max_slope: 1.0, ignore_slope: false, flags: 2 };
        stand_on_surface(body, was_grounded, support, gravity, 1.0 / 60.0, 0.4);
    }
}
impl PropTerrain for Hills {
    fn inside(&self, x: f32, z: f32) -> bool { x.abs() < 10.0 && z.abs() < 10.0 }
    fn height(&self, x: f32, z: f32) -> f32 { height(x, z, self.0) }
    fn solid_near(&self, x: f32, z: f32, reach: f32) -> Vec<Cylinder> { if v(x - TRUNK.x, 0.0, z - TRUNK.z).length() < reach + 1.0 { vec![TRUNK] } else { vec![] } }
}
pub fn walking() -> CharacterSettings {
    CharacterSettings { dt: 1.0 / 60.0, gravity: 22.0, terminal_speed: 20.0, min_vertical_speed: None, step_height: 0.5, skin: 1e-3, sink: 1e-3, snap: 0.4, clear_flags: 2, terrain_gravity: 10.0, walkable: 0.5 }
}
/// Boxes and cut stones strewn about, a roof, and a floor under them if `floored`.
pub fn clutter(r: &mut Random, n: u64, floored: bool) -> Vec<Hull> {
    let mut out: Vec<Hull> = (0..n).map(|k| {
        let at = v(r.range(-9.0, 9.0), r.range(-0.3, 2.5), r.range(-9.0, 9.0));
        let half = v(r.range(0.2, 2.0), r.range(0.05, 1.0), r.range(0.2, 2.0));
        stone(r, half, k % 4).translated(at)
    }).collect();
    if floored { out.push(Hull::boxed(Aabb { min: v(-12.0, -1.0, -12.0), max: v(12.0, 0.0, 12.0) })) }
    let slope = |z: f32| Plane::through(v(0.0, 2.0, 3.0 * z), v(0.0, 3.0, 2.0 * z));
    out.push(Hull::cut(Aabb { min: v(-4.0, 2.0, -3.0), max: v(4.0, 4.0, 3.0) }, &[slope(1.0), slope(-1.0)]).unwrap());
    out
}
fn hash(h: &mut H, b: &Body) { h.v(b.pos); h.v(b.vel); h.n(b.flags as u64) }
pub fn walker_at(r: &mut Random, k: u64) -> Body { Body { pos: within(r, 8.0, 0.0, 8.0) + v(0.0, 1.0 + k as f32 * 0.3, 0.0), vel: Vec3::ZERO, half: v(0.4, 0.9, 0.4), flags: 0 } }
fn walkers(seed: u64, ground: Option<&dyn CharacterTerrain>) -> H {
    let (mut r, mut h) = (Random::seeded(seed), H::new());
    let (mut walls, mut stuck) = (0, 0);
    for scene in 0..6 {
        let solids = clutter(&mut r, 50, ground.is_none());
        let mut settings = walking();
        if scene == 3 { settings.min_vertical_speed = Some(-3.0); settings.walkable = 0.7 }
        for k in 0..16 {
            let mut b = walker_at(&mut r, k);
            let mut wish = Vec3::ZERO;
            for tick in 0..300 {
                if tick % 24 == 0 { wish = within(&mut r, 1.0, 0.0, 1.0) * r.range(0.0, 12.0) }
                b.vel.x = wish.x; b.vel.z = wish.z;
                if b.grounded() && tick % 40 == 13 { b.vel.y = 8.0; b.flags = (b.flags | Body::JUMPING) & !Body::GROUNDED }
                if tick % 97 == 96 { b.pos += within(&mut r, 1.0, 0.5, 1.0) }
                let m = move_character(&mut b, &solids, ground, &settings);
                hash(&mut h, &b); h.b(m.looked);
                match m.wall { None => h.n(1), Some(w) => { walls += 1; h.v(w.normal); h.b(w.bounds); h.f(w.top) } }
                stuck += (m.looked == EVERYWHERE) as u32;
            }
        }
    }
    println!("// {walls} walls, {stuck} taken out");
    h
}
fn props(h: &mut H) {
    let mut r = Random::seeded(33);
    for scene in 0..6 {
        let solids: Vec<Solid> = clutter(&mut r, 50, scene % 2 == 0).into_iter().map(|hull| Solid { hull, entity: EntityId(1) }).collect();
        let hulls: Vec<Hull> = solids.iter().map(|s| s.hull).collect();
        let hills = Hills(1.5);
        for k in 0..30 {
            let half = v(r.range(0.1, 0.4), r.range(0.1, 0.5), r.range(0.1, 0.4));
            let mut b = Body { pos: within(&mut r, 9.0, 0.0, 9.0) + v(0.0, 3.0, 0.0), vel: within(&mut r, 15.0, 15.0, 15.0), half, flags: 0 };
            let s = PropSettings { dt: 1.0 / 60.0, gravity: 22.0, terminal_speed: 40.0, bounce: r.range(0.0, 0.7), friction: 4.0, skin: 1e-3, bounce_min_speed: 2.0, impact_speed: 9.0, impact_keep: 0.6, contact_keep: if k % 5 == 0 { Some(0.8) } else { None } };
            for _ in 0..200 {
                h.b(prop_reach(&b, &s)); h.n(prop_embedded(&b, &hulls, &s) as u64);
                let t = move_prop(&mut b, &solids, if scene % 2 == 0 { None } else { Some(&hills) }, &s);
                hash(h, &b); h.n(t.index.map_or(0, |i| i as u64 + 1)); h.n(t.ground as u64); h.n(t.feature.map_or(0, |i| i as u64 + 1));
            }
        }
    }
}
fn questions(h: &mut H) {
    let mut r = Random::seeded(34);
    let solids = clutter(&mut r, 120, true);
    let half = v(0.4, 0.9, 0.4);
    for k in 0..6000 {
        let (p, q) = (within(&mut r, 9.0, 1.5, 9.0) + v(0.0, 1.5, 0.0), within(&mut r, 9.0, 1.5, 9.0) + v(0.0, 1.5, 0.0));
        h.f(floor_under(p, half, 0.5, r.range(0.0, 3.0), &solids, 1e-3).unwrap_or(f32::MIN));
        h.n(embedded(p, half, 0.5, &solids) as u64);
        h.n(segment_clear(p, q, if k % 2 == 0 { 0.0 } else { GRAZE }, &solids) as u64);
        let mut b = Body { pos: p, vel: within(&mut r, 5.0, 5.0, 5.0), half, flags: 0 };
        unstick(&mut b, &solids, 0.5, 1e-3, match k % 3 { 0 => None, 1 => Some(q), _ => Some(p + within(&mut r, 0.3, 0.3, 0.3)) });
        hash(h, &b);
    }
}
fn arcs(h: &mut H) {
    let mut r = Random::seeded(35);
    for _ in 0..2000 {
        let (speed, heavy, light) = (r.range(-1.0, 14.0), r.range(5.0, 40.0), r.range(1.0, 20.0));
        let a = jump_arc(speed, |vy| if vy < 0.0 { heavy } else { light }, 1.0 / 60.0);
        h.f(a.apex); h.f(a.rising); h.f(a.airborne);
        let (from, to) = (within(&mut r, 20.0, 5.0, 20.0), within(&mut r, 20.0, 5.0, 20.0));
        let to = if speed < 0.0 { v(from.x, to.y, from.z) } else { to };
        let (launch, reaches) = throw_velocity(from, to, r.range(5.0, 30.0), if speed > 13.0 { 0.0 } else { heavy }, 1.0 / 60.0);
        h.v(launch); h.n(reaches as u64);
    }
}
struct Cliff { boxes: Vec<Aabb> }
fn climbers(h: &mut H) {
    let mut r = Random::seeded(36);
    let mut ends = [0; 4];
    for k in 0..600 {
        let x = r.range(-2.0, 2.0);
        let mut boxes = vec![];
        let mut y = 0.0;
        for i in 0..4 { let tall = r.range(0.5, 2.5); boxes.push(Aabb { min: v(x, y, -2.0 + r.range(-1.0, 1.0)), max: v(x + r.range(0.2, 3.0), y + tall, 2.0 + r.range(-1.0, 1.0)) }); y += tall + if i == 2 && k % 5 == 0 { 0.2 } else { 0.0 }; }
        if k % 4 == 0 { boxes.push(Aabb { min: v(x - 2.0, y - 1.0, -3.0), max: v(x, y - 0.8, 3.0) }) }
        let turned = k % 2 == 1; let back = k % 3 == 1;
        let spin = |p: Vec3| { let p = if back { v(-p.x, p.y, p.z) } else { p }; if turned { v(p.z, p.y, p.x) } else { p } };
        let cliff = Cliff { boxes: boxes.iter().map(|b| { let (p, q) = (spin(b.min), spin(b.max)); Aabb { min: p.min(q), max: p.max(q) } }).collect() };
        let half = v(0.4, 0.9, 0.4);
        let mut b = Body { pos: spin(v(x - 0.4, 1.0, r.range(-1.5, 1.5))), vel: Vec3::ZERO, half, flags: 0 };
        let goal = spin(v(x + if k % 7 == 0 { -4.0 } else { 3.0 }, if k % 7 == 0 { 0.0 } else { y }, r.range(-3.0, 3.0)));
        let n = spin(v(-1.0, 0.0, 0.0));
        let climber = Climber { rise: 7.5, side: 3.75, dt: 1.0 / 60.0, mantle: 3.5, vault: (5.5, 6.5) };
        for _ in 0..120 {
            let c = climb(&mut b, n, goal, &climber, |near| cliff.boxes.iter().filter(|b| b.overlaps(near)).copied().collect(), |at| cliff.boxes.iter().any(|b| b.overlaps(at)));
            hash(h, &b);
            let (which, push) = match c { Climbed::Holding => (0, 0.0), Climbed::Mantled => (1, 0.0), Climbed::Vaulted => (2, 0.0), Climbed::LetGo(p) => (3, p) };
            h.n(which); h.f(push); ends[which as usize] += 1;
            if c != Climbed::Holding { break }
        }
    }
    println!("// climbs {ends:?}");
}
fn wedged(h: &mut H) {
    let mut r = Random::seeded(37);
    let rules = Unwedge { spacing: 1.5, room: 1.0, stuck: 12, reach: 6.0, ring: 0.5, teleport: 8.0, half_height: 0.9, over: 0.01, blocked: 0.05 };
    let (mut outs, mut footed) = (0, 0);
    for k in 0..200 {
        let mut pos = v(0.0, 0.9, 0.0);
        let mut f = Footholds::at(pos);
        let mut last = None;
        let mut wish = Vec3::ZERO;
        for tick in 0..400 {
            if tick % 5 == 0 { wish = within(&mut r, 1.0, 0.0, 1.0) }
            let walks = tick / 60 % 2 == 0;
            if walks { pos += wish * 0.2 }
            if tick == 390 { pos.x += 20.0 }
            let stuck = f.track(&rules, pos, last, tick % 3 != 0, wish, k % 9 != 0);
            last = Some(pos);
            h.n(f.count as u64); h.v(f.here); h.n(f.blocked as u64); h.n(f.tried as u64); for p in f.footholds { h.v(p) }
            if stuck {
                let out = f.way_out(&rules, pos, 0.0, |p| p.x > pos.x - 1.0 && k % 4 != 1, |p| p.z > pos.z - 3.0, |x, _| vec![(x * 0.5).floor() * 0.25, 3.0, 90.0]);
                outs += 1; footed += f.footholds().iter().any(|f| Some(*f) == out) as u32;
                h.v(out.unwrap_or(Vec3::ZERO));
                f.start_over(pos);
            }
        }
    }
    println!("// {outs} outs, {footed} to footholds");
}
pub fn run() {
    walkers(31, None).done("walkers");
    walkers(32, Some(&Hills(3.0))).done("walkers on hills");
    let sweeps: [(&str, fn(&mut H)); 6] = [("props", props), ("questions", questions), ("arcs", arcs), ("climbers", climbers), ("wedged", wedged), ("pressed", pressed)];
    for (name, sweep) in sweeps { let mut h = H::new(); sweep(&mut h); h.done(name) }
}
/// People about a beast that walks, turns, rears, charges and comes down on them.
fn pressed(h: &mut H) {
    use integra_physics::press::{Shove, Walker, press};
    use integra_spatial::compound::{Compound, Frame, Part, Upright};
    let part = |from: Vec3, to: Vec3, radius| Part { from, to, radius };
    let stood = [part(v(0.0, 1.4, 1.4), v(0.0, 1.5, 1.8), 0.4), part(v(0.0, 1.2, -1.2), v(0.0, 1.3, 0.9), 0.6), part(v(0.5, 1.1, 0.8), v(0.6, 0.3, 1.3), 0.25), part(v(-0.5, 1.1, 0.8), v(-0.6, 0.3, 1.3), 0.25)];
    let reared = [part(v(0.0, 3.0, 0.6), v(0.0, 3.2, 1.0), 0.4), part(v(0.0, 1.0, -1.0), v(0.0, 2.7, 0.2), 0.6), part(v(0.5, 2.4, 0.5), v(0.6, 2.0, 1.2), 0.25), part(v(-0.5, 2.4, 0.5), v(-0.6, 2.0, 1.2), 0.25)];
    let mut r = Random::seeded(38);
    let mut met = 0;
    for scene in 0..400u64 {
        let shove = Shove { dt: 1.0 / 60.0, speed: r.range(3.0, 12.0), lead: 1 + scene as u32 % 14, headroom: r.range(0.0, 1.5) };
        let turn = within(&mut r, 1.0, 0.0, 1.0).normalize_or(v(0.0, 0.0, 1.0));
        let travel = match scene % 4 { 0 => Vec3::ZERO, 1 => turn * 3.0, 2 => turn * 16.0, _ => v(turn.x * 4.0, -13.0, turn.z * 4.0) };
        let share = r.range(0.0, 1.0);
        let mut origin = if scene % 4 == 3 { v(0.0, 5.0, 0.0) } else { turn * -r.range(0.0, 4.0) };
        let mut at = Upright::within(within(&mut r, 2.0, 0.6, 2.0) + v(0.0, 1.5, 0.0), v(0.35, 0.9, 0.35));
        let mut vel = within(&mut r, 9.0, 9.0, 9.0);
        let stands = scene % 3 != 0;
        for _ in 0..60 {
            origin = origin + travel * shove.dt;
            if stands { vel.y = 0.0 } else { vel.y -= 22.0 * shove.dt }
            at.centre += vel * shove.dt;
            let body = Compound::blend([(1.0 - share, &stood[..]), (share, &reared[..])]).placed(&Frame { origin, facing: turn });
            match press(&Walker { at, vel, stands }, &body, travel, at.centre - origin, &shove) {
                None => h.n(1),
                Some(p) => { met += 1; h.v(p.by); h.v(p.shove); h.v(p.vel); at.centre += p.by; vel = p.vel }
            }
        }
        h.v(at.centre);
    }
    println!("// {met} pressed");
}
