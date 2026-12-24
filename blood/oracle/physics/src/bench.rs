//! What `physics/bench_tests.blood` measures, the middle of several rounds.
use super::*;
use integra_physics::rigid::{Body, Form, Rigid, Rigids, Settings, Turn};
use rigid::{Yard, slab, walls};
fn pit(count: usize) {
    let mut r = Random::seeded(8);
    let forms: Vec<Form> = (0..count).map(|_| Form::of(&Hull::boxed(Aabb::from_center(Vec3::ZERO, v(r.range(0.15, 0.5), r.range(0.15, 0.5), r.range(0.15, 0.5)))), 400.0)).collect();
    let mut bodies: Vec<Body> = forms.iter().enumerate().map(|(k, form)| {
        let at = v(r.range(-4.5, 4.5), 1.0 + k as f32 * 0.12, r.range(-4.5, 4.5));
        let turn = Turn::small(within(&mut r, 1.5, 1.5, 1.5));
        Body::new(Rigid { turn, ..Rigid::at(at) }, form)
    }).collect();
    let mut hulls = vec![slab(v(0.0, -0.5, 0.0), v(20.0, 0.5, 20.0))];
    hulls.extend(walls(5.0));
    let yard = Yard { hulls, rolls: 0.0 };
    let settings = Settings { dt: 1.0 / 60.0, gravity: v(0.0, -9.81, 0.0), terminal_speed: 60.0 };
    let mut rigids = Rigids::default();
    for _ in 0..150 { rigids.step(&mut bodies, &yard, &settings) }
    let start = bodies.clone();
    let mut times: Vec<f64> = (0..200).map(|_| { bodies.copy_from_slice(&start); let t = std::time::Instant::now(); rigids.step(&mut bodies, &yard, &settings); t.elapsed().as_secs_f64() * 1e6 }).collect();
    times.sort_by(f64::total_cmp);
    println!("pit of {count}: {:.1} us a tick (least {:.1}, {} awake)", times[100], times[0], bodies.iter().filter(|b| !b.state.asleep()).count());
}
fn crowd(name: &str, ground: Option<&dyn integra_physics::CharacterTerrain>) {
    use integra_physics::move_character;
    let mut r = Random::seeded(9);
    let solids = walk::clutter(&mut r, 60, ground.is_none());
    let settings = walk::walking();
    let (mut start, mut wishes) = (vec![], vec![]);
    for k in 0..64 {
        let mut b = walk::walker_at(&mut r, k % 8);
        for _ in 0..60 { move_character(&mut b, &solids, ground, &settings); }
        start.push(b); wishes.push(within(&mut r, 7.0, 0.0, 7.0));
    }
    let mut times: Vec<f64> = (0..2000).map(|_| {
        let t = std::time::Instant::now();
        let mut sum = 0u64;
        for k in 0..64 {
            let mut b = start[k];
            for _ in 0..10 { b.vel.x = wishes[k].x; b.vel.z = wishes[k].z; move_character(&mut b, &solids, ground, &settings); }
            sum ^= b.pos.x.to_bits() as u64;
        }
        std::hint::black_box(sum);
        t.elapsed().as_secs_f64() * 1e6
    }).collect();
    times.sort_by(f64::total_cmp);
    println!("{name}: {:.1} us the 640 steps (least {:.1})", times[1000], times[0]);
}
pub fn run() { crowd("walk in clutter", None); crowd("walk on hills", Some(&walk::Hills(3.0))); pit(50); pit(200); pit(500); }
