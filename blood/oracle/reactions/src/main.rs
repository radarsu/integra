//! Plays the Rust elements over random rule tables and fields, and over the game's own rules, and prints a
//! line of hashes per story: `reactions/golden_tests.blood` plays the same ones. `bench`: times the step
//! (`reactions/bench_tests.blood` times the same scenes). `refused`: what the Rust says of each rule file in
//! `refused.jsonl`.

use std::sync::Arc;
use std::time::Instant;

use integra_kernel::{EntityId, Schedule, Schema, TickInput, World};
use integra_kernel::math::{Aabb, Vec3};
use integra_math::hash::Fnv64;
use integra_math::random::{Rng, keyed};
use integra_reactions::*;
use serde_json::Value;

const GAME: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data/elements/rules.json");

/// Ground in three-metre patches: void, two lakes, platforms over a floor, seeps, steps and bare ground.
#[derive(Clone, Copy)]
struct Land { seed: u64, lake: Option<usize>, pond: Option<usize>, seep: Option<usize>, bare: Option<usize> }

impl Land {
    fn patch(&self, x: f32, z: f32) -> u64 {
        let of = |v: f32| (v / 3.0).floor() as i32 as u32 as u64;
        keyed(&[self.seed, of(x), of(z)]) % 12
    }
}

impl Host for Land {
    fn ground(&self, x: f32, z: f32, top: f32) -> Option<Ground> {
        let g = match self.patch(x, z) {
            0 => return None,
            1 | 2 => Ground::new(-0.25, self.lake).in_region(3),
            3 => Ground::new(-0.5, self.pond).in_region(7),
            4 if top >= 2.0 => Ground::new(2.0, None),
            5 => Ground::new(0.0, self.seep),
            6 => Ground::new(0.5, self.bare),
            7 => Ground::new(0.125, None),
            _ => Ground::new(0.0, self.bare),
        };
        (g.height <= top).then_some(g)
    }
    fn plain(&self, defs: &Defs, [x0, z0, x1, z1]: [f32; 4]) -> bool {
        let bare = self.bare.is_none_or(|m| defs.is_bare(m));
        let plain = |k: u64| matches!(k, 0 | 7) || (bare && !matches!(k, 1 | 2 | 3 | 5));
        let of = |v: f32| (v / 3.0).floor();
        of(x0) == of(x1) && of(z0) == of(z1) && plain(self.patch(x0, z0))
    }
}

fn pick(r: &mut Rng, of: &[usize]) -> Ref {
    if of.is_empty() || r.below(3) == 0 { return Ref::NONE }
    Ref::to(of[r.below(of.len() as u32) as usize])
}
fn one_in(r: &mut Rng, n: u32) -> bool { r.below(n) == 0 }
fn effects(r: &mut Rng) -> Effects {
    let harm = r.range(0.0, 50.0);
    let move_scale = r.unit();
    Effects { harm, move_scale, traction: r.unit() }
}
fn named<T>(def: T) -> Named<T> { Named { name: String::new(), def, look: Value::Null } }

fn drawn(r: &mut Rng) -> Rules {
    let (ns, nm, na) = (4 + r.below(5) as usize, 4 + r.below(12) as usize, 3 + r.below(6) as usize);
    let settings = Settings {
        cell: [0.3, 0.5, 1.0, 1.7][r.below(4) as usize],
        cloud_height: r.range(0.6, 3.0),
        level_tolerance: r.range(0.2, 1.0),
        chain_limit: r.below(120),
    };
    let all: Vec<usize> = (0..ns).collect();
    let afflictions: Vec<usize> = (0..na).collect();
    let (mut grounds, mut airs, mut surfaces) = (vec![], vec![], vec![]);
    let kinds: Vec<(u32, bool)> = (0..nm).map(|i| {
        let air = one_in(r, 3);
        let bare = one_in(r, 5) && !air;
        if air { airs.push(i) } else { surfaces.push(i); if !bare { grounds.push(i) } }
        (air as u32, bare)
    }).collect();
    let stimuli = (0..ns).map(|_| named(Stimulus { fallback: if one_in(r, 2) { pick(r, &all) } else { Ref::NONE } })).collect();
    let materials = kinds.iter().map(|&(layer, bare)| {
        let mut m = Material { layer, contact: pick(r, &all), tags: 1 << r.below(4), ..Material::default() };
        m.effects = effects(r);
        if bare { m.bare = 1; return named(m) }
        let long = [1, 40, 90, 300][r.below(4) as usize];
        m.duration_ticks = if long == 1 { 0 } else { 1 + r.below(long) };
        m.decays_to = pick(r, if layer == 1 { &airs } else { &grounds });
        if layer == 0 { m.leaves = pick(r, &airs) }
        if one_in(r, 2) { m.emit = pick(r, &all) }
        m.emit_every = 1 + r.below(12);
        m.emit_chance = if one_in(r, 2) { 1.0 } else { r.unit() };
        if m.duration_ticks > 0 && one_in(r, 3) { m.emit_for = 1 + r.below(20) }
        named(m)
    }).collect();
    let statuses = (0..na).map(|_| {
        let mut s = Status { duration_ticks: r.below(200), emit: pick(r, &all), tags: 1 << r.below(4), ..Status::default() };
        s.emit_every = 1 + r.below(20);
        if one_in(r, 3) { s.emit_for = 1 + r.below(60) }
        s.effects = effects(r);
        named(s)
    }).collect();
    let mut rules = vec![];
    let outcomes = |r: &mut Rng, rule: &mut Rule| {
        if one_in(r, 3) { rule.duration_ticks = 1 + r.below(100) }
        if one_in(r, 4) { rule.emit = pick(r, &all) }
        rule.radius = r.range(0.0, 1.5);
        if one_in(r, 4) { rule.signal = Ref(1 + r.below(4)) }
        rule.magnitude = r.unit();
    };
    for _ in 0..10 + r.below(30) {
        let when = r.below(ns as u32);
        let air = one_in(r, 3);
        let mut rule = Rule { when, scope: air as u32, ..Rule::default() };
        rule.on_kind = [0, 0, 1, 2][r.below(4) as usize];
        let on = if air { &airs } else { &surfaces };
        if rule.on_kind == 0 {
            if on.is_empty() { rule.on_kind = 1 } else {
                rule.on = Ref::to(on[r.below(on.len() as u32) as usize]);
                rule.flood = one_in(r, 3) as u32;
            }
        }
        match r.below(4) {
            0 => rule.clear = 1,
            1 | 2 => rule.becomes = pick(r, if air { &airs } else { &grounds }),
            _ => {}
        }
        if !air && one_in(r, 3) { rule.air = pick(r, &airs) }
        outcomes(r, &mut rule);
        rules.push(rule);
    }
    for _ in 0..4 + r.below(14) {
        let mut rule = Rule { when: r.below(ns as u32), scope: 2, ..Rule::default() };
        rule.on_kind = r.below(3);
        if rule.on_kind == 0 { rule.on = Ref::to(r.below(na as u32) as usize) }
        rule.add = pick(r, &afflictions);
        rule.remove = pick(r, &afflictions);
        rule.stop = one_in(r, 4) as u32;
        outcomes(r, &mut rule);
        rules.push(rule);
    }
    Rules { name: String::new(), settings, tags: vec![], stimuli, materials, statuses, signals: vec![], rules, game: Value::Null }
}

fn world_of(rules: &Rules) -> World {
    let mut w = World::new(Arc::new(register(Schema::builder()).build()));
    rules.spawn(&mut w);
    w
}

#[derive(Default)]
struct Hashes { state: Fnv64, bytes: Fnv64, signals: Fnv64, asked: Fnv64 }

fn put32(h: &mut Fnv64, x: u32) { h.write(&x.to_le_bytes()) }
fn write_ref(h: &mut Fnv64, r: Option<usize>) { put32(h, r.map_or(0, |i| i as u32 + 1)) }
fn write_at(h: &mut Fnv64, at: Vec3) { for v in [at.x, at.y, at.z] { h.write_f32(v) } }
fn write_signals(h: &mut Fnv64, signals: &[Signal]) {
    put32(h, signals.len() as u32);
    for s in signals {
        h.write_u64(s.kind as u64);
        write_at(h, s.at);
        h.write_f32(s.magnitude);
        h.write_u64(s.source.0);
        h.write_u64(s.entity.0);
    }
}
fn write_statuses(h: &mut Fnv64, s: &Statuses) {
    for a in &s.slots {
        h.write_u64(a.source.0);
        for v in [a.status as u32, a.ticks as u32, a.age] { put32(h, v) }
    }
    put32(h, s.immune);
}

struct Body { entity: EntityId, at: Vec3, half: Vec3 }

fn place(r: &mut Rng) -> Vec3 {
    let x = r.range(-12.0, 12.0);
    let y = [0.0, 0.0, 0.1, 1.9][r.below(4) as usize];
    Vec3::new(x, y, r.range(-12.0, 12.0))
}
fn body(w: &mut World, r: &mut Rng) -> Body {
    let entity = w.spawn();
    if !one_in(r, 8) { w.insert(entity, Statuses::new(r.below(256) & r.below(256))); }
    let x = 0.15 + r.unit() * 1.2;
    let half = Vec3::new(x, 0.9, 0.15 + r.unit() * 1.2);
    Body { entity, at: place(r), half }
}

fn story(rules: &Rules, land: Land, r: &mut Rng, ticks: u64) -> Hashes {
    let mut w = world_of(rules);
    let mut h = Hashes::default();
    let clockwork: Schedule<()> = Schedule::new();
    let (ns, nm) = (rules.stimuli.len() as u32, rules.materials.len() as u32);
    let airs: Vec<usize> = (0..nm as usize).filter(|&m| rules.materials[m].def.layer == 1).collect();
    let grounds: Vec<usize> = (0..nm as usize).filter(|&m| rules.materials[m].def.layer == 0 && rules.materials[m].def.bare == 0).collect();
    let mut bodies: Vec<Body> = (0..16).map(|_| body(&mut w, r)).collect();
    let mut early = None;
    for tick in 0..ticks {
        for b in &mut bodies {
            b.at.x = (b.at.x + r.range(-0.4, 0.4)).clamp(-12.0, 12.0);
            b.at.z = (b.at.z + r.range(-0.4, 0.4)).clamp(-12.0, 12.0);
            let floor = land.ground(b.at.x, b.at.z, 10.0).map_or(0.0, |g| g.height);
            b.at.y = floor + b.half.y + if one_in(r, 10) { 1.5 } else { r.range(-0.2, 0.35) };
        }
        if r.below(40) == 0 {
            let k = r.below(16) as usize;
            w.despawn(bodies[k].entity);
            bodies[k] = body(&mut w, r);
        }
        let reactors: Vec<Reactor> =
            bodies.iter().map(|b| Reactor { entity: b.entity, bounds: Aabb { min: b.at - b.half, max: b.at + b.half } }).collect();
        if tick % 16 == 3 {
            let mut f = Field::load(&w);
            for _ in 0..12 {
                let at = f.coord(r.range(-12.0, 12.0), r.range(-12.0, 12.0));
                let mut c = Cell { ground: pick(r, &grounds).0 as u8, air: pick(r, &airs).0 as u8, ..Cell::default() };
                c.height = [0, 0, -25, 50, 200][r.below(5) as usize];
                if !one_in(r, 3) { c.ground_until = f.until(1 + r.below(150)) }
                if !one_in(r, 3) { c.air_until = f.until(1 + r.below(150)) }
                c.source = r.below(24);
                f.set(at, c);
            }
            let material = pick(r, &grounds).0 as u8;
            let until = f.until(r.below(80));
            match r.below(4) {
                0 => f.drain(3),
                1 if material != 0 => {
                    f.set_flood(Flood { region: 3, material, native: land.lake.map_or(0, |m| m as u8 + 1), height: -25, until, source: 5 })
                }
                _ => {}
            }
            f.store(&mut w);
        }
        if one_in(r, 5) {
            let hits: Vec<Application> = (0..1 + r.below(3)).map(|_| {
                let stimulus = r.below(ns) as usize;
                let at = place(r);
                let radius = r.range(0.0, 2.5);
                let source = if one_in(r, 3) { EntityId::NONE } else { bodies[r.below(16) as usize].entity };
                let field = !one_in(r, 6);
                Application { stimulus, at, radius, source, field, entities: !one_in(r, 6) }
            }).collect();
            let raised = apply(&mut w, &land, &reactors, &hits);
            write_signals(&mut h.signals, &raised);
        }
        let raised = step(&mut w, &land, &reactors);
        write_signals(&mut h.signals, &raised);
        write_signals(&mut h.signals, &merge(raised, 1.0));
        h.state.write_u64(w.state_hash().0);

        let f = Field::load(&w);
        let defs = Defs::of(&w);
        let tags = 1 << r.below(4);
        let veil = f.veil(&defs, tags);
        for _ in 0..3 {
            let from = place(r) + Vec3::new(0.0, 1.0, 0.0);
            let to = place(r) + Vec3::new(0.0, 1.0, 0.0);
            let margin = [0.0, 0.5][r.below(2) as usize];
            let depth = r.range(0.0, 2.0);
            put32(&mut h.asked, f.blocks_line(&defs, tags, from, to, margin, depth) as u32);
            put32(&mut h.asked, veil.as_ref().is_some_and(|v| v.blocks_line(from, to, margin, depth, f.now())) as u32);
        }
        for b in &reactors {
            let i = influence(&w, &f, &defs, &land, b.entity, b.bounds);
            for v in [i.effects.harm, i.effects.move_scale, i.effects.traction] { h.asked.write_f32(v) }
            put32(&mut h.asked, i.tags);
            write_ref(&mut h.asked, i.ground);
            write_ref(&mut h.asked, i.air);
            let c = b.bounds.center();
            if let Some(l) = f.lying(&land, f.coord(c.x, c.z), b.bounds.min.y, [0.3, 0.6]) {
                write_ref(&mut h.asked, l.material);
                put32(&mut h.asked, l.culprit);
                h.asked.write_f32(l.level);
            }
        }
        let some = bodies[r.below(16) as usize].entity;
        let now = w.get::<Statuses>(some).copied().unwrap_or_default();
        if let Some(worst) = now.worst(&defs) { h.asked.write_u64(worst.source.0) }
        let hits = [r.below(ns) as usize, r.below(ns) as usize];
        write_statuses(&mut h.asked, &defs.statuses_from(&hits, now));

        if tick % 20 == 0 { h.bytes.write(w.snapshot().as_bytes()) }
        if tick == ticks / 2 { early = Some(w.snapshot()) }
        if tick == ticks * 3 / 4 { w.rewind(early.as_ref().unwrap().as_bytes(), |id| id.0 % 3 == 1).unwrap() }
        tick_on(&clockwork, &mut w);
    }
    h
}

fn tick_on(clockwork: &Schedule<()>, w: &mut World) {
    let input = TickInput::new(w.tick());
    clockwork.run(w, &input);
}

fn game() -> (Rules, Land) {
    let rules = Rules::from_json(&std::fs::read_to_string(GAME).unwrap()).unwrap();
    let land = land_of(&rules);
    (rules, land)
}
fn land_of(rules: &Rules) -> Land {
    let m = |name: &str| rules.material(name);
    Land { seed: 5, lake: m("water"), pond: m("water"), seep: m("oil"), bare: m("grass") }
}

fn print(name: &str, h: Hashes) {
    println!("{name} {:016x} {:016x} {:016x} {:016x}", h.state.finish(), h.bytes.finish(), h.signals.finish(), h.asked.finish());
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("bench") => return bench(),
        Some("refused") => {
            for line in std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/refused.jsonl")).unwrap().lines() {
                println!("{}", Rules::from_json(line).err().unwrap_or("taken".into()));
            }
            return;
        }
        _ => {}
    }
    for seed in 0..40 {
        let mut r = Rng::seeded(1000 + seed);
        let rules = drawn(&mut r);
        let of = |bare: bool| -> Vec<usize> {
            (0..rules.materials.len()).filter(|&m| { let d = &rules.materials[m].def; d.layer == 0 && (d.bare != 0) == bare }).collect()
        };
        let (grounds, bares) = (of(false), of(true));
        let lake = pick(&mut r, &grounds).get();
        let pond = pick(&mut r, &grounds).get();
        let seep = pick(&mut r, &grounds).get();
        let land = Land { seed, lake, pond, seep, bare: pick(&mut r, &bares).get() };
        // The fields of two grow without end.
        let ticks = if matches!(seed, 2 | 36) { 100 } else { 240 };
        print(&format!("drawn{seed}"), story(&rules, land, &mut r, ticks));
    }
    let (rules, land) = game();
    for seed in 0..4 { print(&format!("game{seed}"), story(&rules, land, &mut Rng::seeded(seed), 600)) }
}

// ---- Times ----

/// Milliseconds a play takes, the least of many.
fn time(name: &str, mut play: impl FnMut()) {
    let start = Instant::now();
    let mut best = f64::MAX;
    while start.elapsed().as_secs_f64() < 4.0 {
        let t = Instant::now();
        play();
        best = best.min(t.elapsed().as_secs_f64());
    }
    println!("{name}: {:.0} us", best * 1e6);
}

fn bench() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../reactions/lab_tests.blood")).unwrap();
    let rules = Rules::from_json(text.split("\"\"\"").nth(1).unwrap()).unwrap();
    let land = land_of(&rules);
    let clockwork: Schedule<()> = Schedule::new();
    let m = |name: &str| rules.material(name).unwrap() as u8 + 1;
    let open = Land { seed: 0, lake: None, pond: None, seep: None, bare: land.bare };
    // A patch of oil 48 cells a side on open grass, lit at a corner: 240 ticks of a fire crossing it.
    let mut oil = world_of(&rules);
    let mut f = Field::load(&oil);
    for j in 0..48 { for i in 0..48 { f.set((i, j), Cell { ground: m("oil"), ..Cell::default() }) } }
    f.store(&mut oil);
    let fire = Application::new(rules.stimulus("fire").unwrap(), Vec3::new(1.0, 0.0, 1.0), 1.0, EntityId::NONE);
    apply(&mut oil, &Flat(open), &[], &[fire]);
    time("fire", || {
        let mut w = oil.clone();
        for _ in 0..240 { step(&mut w, &Flat(open), &[]); tick_on(&clockwork, &mut w); }
    });
    // Two hundred bodies standing about the land, puddles, fires and clouds under and around them.
    let mut crowd = world_of(&rules);
    let mut r = Rng::seeded(3);
    let mut reactors = vec![];
    for _ in 0..200 {
        let b = body(&mut crowd, &mut r);
        crowd.insert(b.entity, Statuses::default());
        let at = Vec3::new(b.at.x, land.ground(b.at.x, b.at.z, 10.0).map_or(0.0, |g| g.height) + 0.9, b.at.z);
        reactors.push(Reactor { entity: b.entity, bounds: Aabb { min: at - b.half, max: at + b.half } });
    }
    let mut f = Field::load(&crowd);
    for _ in 0..600 {
        let at = f.coord(r.range(-12.0, 12.0), r.range(-12.0, 12.0));
        f.set(at, Cell { ground: m("water"), air: m("smoke"), air_until: 60_000, ..Cell::default() });
    }
    f.store(&mut crowd);
    time("crowd", || {
        let mut w = crowd.clone();
        for _ in 0..240 { step(&mut w, &land, &reactors); tick_on(&clockwork, &mut w); }
    });
    // A field of lasting puddles and slow smoke, with nobody about.
    time("quiet", || {
        let mut w = crowd.clone();
        for _ in 0..240 { step(&mut w, &land, &[]); tick_on(&clockwork, &mut w); }
    });
}

/// Grass everywhere at 0.
struct Flat(Land);
impl Host for Flat {
    fn ground(&self, _: f32, _: f32, top: f32) -> Option<Ground> { (top >= 0.0).then(|| Ground::new(0.0, self.0.bare)) }
    fn plain(&self, _: &Defs, _: [f32; 4]) -> bool { true }
}
