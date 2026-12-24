//! The client's policies and records driven by drawn events, and everything they say, as text: what
//! `web/golden_tests.blood` must say too. `cargo run` prints a hash of each part's text, `cargo run -- PART` the text;
//! `cargo run -- cost` how long the ones asked every frame take.
use integra_client::{Cause, Correction};
use integra_math::{hash::Fnv64, random::Rng};
use integra_kernel::math::Vec3;
use integra_protocol::{Arrival, Travel};
use integra_web::cache::{Cache, Effect, Spec};
use integra_web::flight::{self, Glance, Laps, anomalies::*, network::Network, pace::FramePace};
use integra_web::loading::sharpness::{Level, Sharpness, Tuning};
use integra_web::loads::{self, Load, Source};
use integra_web::pool::{Bounds, Pool, Task};
use integra_web::resolution::Resolution;
use integra_web::store::{self, Index, Kept};
use integra_web::stream::{Grid, Layout, Points, Reach};
use integra_web::{cache, journal};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::rc::Rc;
use std::time::Instant;

fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T { of[r.below(of.len() as u32) as usize] }

/// A number of eighths below `n`, exact at any width.
fn eighths(r: &mut Rng, n: u32) -> f64 { r.below(n * 8) as f64 / 8.0 }

fn bytes(r: &mut Rng, most: u32) -> Vec<u8> { (0..r.below(most + 1)).map(|_| r.below(256) as u8).collect() }

const NUMBERS: [f64; 10] = [0.1, 1e-7, 1.5e300, 1e16, 123456789012345680.0, 1e21, -0.0, 5e-324, 2.0, -1234.5];
const TEXTS: [&str; 6] = ["", "wolf", "żółw \u{1f43a}", "a\"b\\c\n\t\u{1}/", "\u{7f}\u{2028}<&>", "0"];
const KEYS: [&str; 9] = ["a", "b", "kind", "frame", "events", "t_ms", "Z", "ą", "message"];

fn value(r: &mut Rng, depth: u32) -> Value {
    match r.below(if depth > 0 { 9 } else { 7 }) {
        0 => Value::Null,
        1 => (r.below(2) == 0).into(),
        2 => (r.below(1000) as i64 - 500).into(),
        3 => r.next_u64().into(),
        4 => (r.below(1 << 30) as f64 / (1 + r.below(1000)) as f64).into(),
        5 => pick(r, &NUMBERS).into(),
        6 => pick(r, &TEXTS).into(),
        7 => (0..r.below(4)).map(|_| value(r, depth - 1)).collect::<Vec<_>>().into(),
        _ => object(r, depth - 1),
    }
}

fn object(r: &mut Rng, depth: u32) -> Value {
    let mut out = Map::new();
    for _ in 0..r.below(5) {
        let key = pick(r, &KEYS);
        out.insert(key.into(), value(r, depth));
    }
    out.into()
}

// ---- What the parts say ----

fn keys(out: &mut String) {
    let mut r = Rng::seeded(1);
    for _ in 0..4000 {
        let code = pick(&mut r, &["client.0123.wasm", "", "a/b.wasm", "żółw"]);
        let parts: Vec<(&str, u64)> =
            (0..r.below(4)).map(|_| (pick(&mut r, &["main", "lazy", "b"]), r.next_u64())).collect();
        let build = cache::identity(code, parts);
        let order = bytes(&mut r, 60);
        let quota = if r.below(4) == 0 { None } else { Some(r.below(1 << 31) as f64 * eighths(&mut r, 3)) };
        let (content, listing, key) =
            (cache::content_key(&build, &order), cache::listing_key(&build, &order), store::key(&build, &order));
        writeln!(out, "{build} {content} {} {listing} {key} {}", cache::build_name(&build), store::cap(quota)).unwrap();
    }
}

fn numbers(out: &mut String) {
    let mut r = Rng::seeded(12);
    for _ in 0..6000 {
        let mut text = String::from(if r.below(4) == 0 { "-" } else { "" });
        let whole = 10u32.pow(r.below(9) as u32);
        write!(text, "{}", r.below(whole)).unwrap();
        if r.below(3) > 0 {
            let places = 1 + r.below(6) as usize;
            write!(text, ".{:0places$}", r.below(10u32.pow(places as u32))).unwrap();
        }
        if r.below(3) == 0 { write!(text, "e{}", r.below(33) as i32 - 16).unwrap(); }
        writeln!(out, "{text} {}", serde_json::from_str::<Value>(&text).unwrap()).unwrap();
    }
}

fn index(out: &mut String) {
    let mut r = Rng::seeded(2);
    for _ in 0..300 {
        let mut index = Index::new([]);
        for _ in 0..60 {
            let key = format!("k{}", r.below(30));
            match r.below(6) {
                0..3 => {
                    let build = pick(&mut r, &["old", "new", "older"]).to_string();
                    let kept = Kept { build, bytes: r.below(1000) as u64, used: r.below(50) as f64 };
                    index.insert(key, kept);
                }
                3 => index.touch(&key, r.below(100) as f64),
                4 => index.remove(&key),
                _ => {
                    let (cap, incoming) = (r.below(9000) as u64, r.below(3000) as u64);
                    writeln!(out, "{:?} {}", index.room("new", cap, incoming), index.total()).unwrap();
                }
            }
        }
    }
}

fn task(task: &Task<()>) -> String { format!("{} {} {}", task.key, task.priority(), task.cancelled()) }

fn pool(out: &mut String) {
    let mut r = Rng::seeded(3);
    for _ in 0..200 {
        let bounds = Bounds { most: r.below(6) as usize, gb_each: eighths(&mut r, 3) };
        let memory = if r.below(3) == 0 { None } else { Some(eighths(&mut r, 9)) };
        let size = bounds.size(eighths(&mut r, 20), memory);
        writeln!(out, "size {size}").unwrap();
        let eager = r.below(3) == 0;
        let fresh = || if eager { Pool::<u32, ()>::eager() } else { Pool::default() };
        let (mut pool, warm, mut now) = (fresh(), r.below(3) as usize, 0.0);
        for _ in 0..200 {
            now += eighths(&mut r, 200);
            let key = format!("k{}", r.below(12));
            let id = r.below(12);
            match r.below(12) {
                0..3 => {
                    let affinity = if r.below(2) == 0 { None } else { Some(r.below(3) as u64) };
                    writeln!(out, "ask {key} {}", pool.ask(&key, (), r.below(5) as f64, affinity)).unwrap();
                }
                3 => writeln!(out, "move {}", pool.prioritise(&key, r.below(5) as f64)).unwrap(),
                4 => writeln!(out, "cancel {:?}", pool.cancel(&key).map(|gone| task(&gone))).unwrap(),
                5 => {
                    for _ in 0..pool.to_start(size, warm) {
                        writeln!(out, "hire {:?}", pool.hire(Ok::<u32, ()>).ok()).unwrap();
                    }
                }
                6 => pool.ready(id, now),
                7 | 8 => {
                    for one in pool.assign(r.below(4) as usize) {
                        writeln!(out, "assign {} {} {}", one.id, one.task.key, one.fresh).unwrap();
                    }
                }
                9 => writeln!(out, "finished {:?}", pool.finished(id, now).map(|done| task(&done))).unwrap(),
                10 => {
                    let (worker, crash) = pool.crashed(id);
                    let failed = crash.failed.map(|failed| task(&failed));
                    writeln!(out, "crashed {} {failed:?} {}", worker.is_some(), crash.off).unwrap();
                    if crash.off {
                        let (workers, tasks) = pool.disband();
                        let tasks: Vec<String> = tasks.iter().map(task).collect();
                        writeln!(out, "disband {workers:?} {tasks:?}").unwrap();
                        pool = fresh();
                    }
                }
                _ => writeln!(out, "idle {:?}", pool.idle(now, 300.0, warm)).unwrap(),
            }
            writeln!(out, "{} {} {} {}", pool.has(&key), pool.waiting(), pool.busy(), pool.free()).unwrap();
        }
    }
}

/// The build numbered `i` of twelve: always asked with the same.
fn spec(i: u32, priority: f64) -> Spec {
    Spec {
        kind: ["chunk", "town"][i as usize % 2],
        content: format!("c{i:02}"),
        input: Rc::new(vec![i as u8, i as u8 % 4]),
        patience: [0.0, 50.0, 400.0][i as usize % 3],
        kept: i % 5 != 0,
        group: [Some("g0".to_string()), Some("g1".to_string()), None][i as usize % 3].clone(),
        after: (i.is_multiple_of(4) && i > 0).then(|| (i as u64 / 4, format!("c{:02}", i - 1))),
        priority,
    }
}

fn answer(i: u32) -> Vec<u8> { vec![i as u8; (5 * i as usize) % 37] }

fn done(effect: &Effect) -> String {
    match effect {
        Effect::Look(content) => format!("look {content}"),
        Effect::Peek(affinity, content) => format!("peek {affinity} {content}"),
        Effect::List(group) => format!("list {group}"),
        Effect::Fetch(content) => format!("fetch {content}"),
        Effect::Compute { content, input, priority, affinity, extra } => {
            format!("compute {content} {input:?} {priority} {affinity:?} {extra:?}")
        }
        Effect::Cancel(content) => format!("cancel {content}"),
        Effect::Prioritise(content, priority) => format!("prioritise {content} {priority}"),
    }
}

fn caches(out: &mut String) {
    let mut r = Rng::seeded(4);
    for _ in 0..300 {
        let (mut cache, mut now) = (Cache::new(r.below(3) > 0, 64), 0.0);
        loads::begin("run", now);
        for _ in 0..150 {
            now += eighths(&mut r, 200);
            let (i, asker) = (r.below(12), format!("a{}", r.below(6)));
            let content = format!("c{i:02}");
            match r.below(15) {
                0..4 => {
                    let priority = r.below(9) as f64;
                    writeln!(out, "ask {asker} {content} {}", cache.ask(&asker, spec(i, priority), now)).unwrap();
                }
                4 => cache.found(&content, Rc::new(answer(i)), pick(&mut r, &[Source::Kept, Source::Server])),
                5 => cache.missed(&content, now),
                6 | 7 => {
                    let built = if r.below(5) == 0 { Err("no luck".to_string()) } else { Ok(Rc::new(answer(i))) };
                    cache.built(&content, built, Source::Worker, eighths(&mut r, 90));
                }
                8 => cache.lost(&content),
                9 => {
                    let group = pick(&mut r, &["g0", "g1"]);
                    let keys = (r.below(3) > 0)
                        .then(|| (0..r.below(6)).map(|_| format!("c{:02}", r.below(12))).collect::<BTreeSet<_>>());
                    cache.listed(group, keys, now);
                }
                10 => cache.unserved(&content, now),
                11 => {
                    if let Some((content, input, start)) = cache.due(&asker, now) {
                        writeln!(out, "due {content} {input:?} {:?}", start.map(|s| s.to_vec()).unwrap_or_default()).unwrap();
                        cache.built(&content, Ok(Rc::new(answer(input[0] as u32))), Source::Page, 1.0);
                    }
                }
                12 => {
                    if let Some(taken) = cache.take(&asker) { writeln!(out, "take {taken:?}").unwrap(); }
                }
                13 => match r.below(9) {
                    0 => cache.lose_store(),
                    1..4 => cache.forget(&asker),
                    4 => cache.forget("a"),
                    _ => cache.prioritise(&asker, r.below(9) as f64),
                },
                _ => cache.tick(now),
            }
            for effect in cache.effects() { writeln!(out, "{}", done(&effect)).unwrap(); }
            let (asked, listed) = (cache.asked(&asker), cache.on_server("g0", &content));
            writeln!(out, "{asked} {} {listed:?} {:?}", cache.ready(&asker), cache.content_of(&asker)).unwrap();
        }
        writeln!(out, "{}", loads::end(now).unwrap()).unwrap();
    }
}

/// A machine for a time: its display's period, and what a frame costs.
struct Machine { period: f64, fixed: f64, area: f64, work: f64, stamps: bool }

fn machine(r: &mut Rng) -> Machine {
    let period = 1000.0 / pick(r, &[60.0, 75.0, 90.0, 120.0, 144.0, 240.0]);
    let (fixed, area) = (eighths(r, 6), eighths(r, 24));
    Machine { period, fixed, area, work: eighths(r, 8), stamps: r.below(2) == 0 }
}

impl Machine {
    /// How long a frame at `scale` takes the GPU, drawn a little apart from the last.
    fn gpu(&self, r: &mut Rng, scale: f32) -> f64 {
        self.fixed + self.area * scale as f64 * scale as f64 + eighths(r, 2) / 4.0
    }

    fn gap(&self, r: &mut Rng, cost: f64) -> f64 {
        let hitch = if r.below(400) == 0 { eighths(r, 300) } else { 0.0 };
        (cost / self.period).ceil().max(1.0) * self.period + hitch
    }
}

/// The area learned to a hundred-thousandth: its logarithms are the system's here and the engine's own there.
fn resolution(out: &mut String) {
    let mut r = Rng::seeded(5);
    for _ in 0..60 {
        let (least, ceiling) = (pick(&mut r, &[0.5f32, 0.6, 0.35, 1.0]), pick(&mut r, &[1.0f32, 1.5, 0.8, 2.0]));
        let (mut resolution, mut now) = (Resolution::new(least, ceiling), 0.0);
        for at in 0..6 {
            let machine = machine(&mut r);
            for frame in 0..2500u64 {
                let gpu = machine.gpu(&mut r, resolution.scale());
                let work = machine.work + eighths(&mut r, 2) / 8.0;
                now += machine.gap(&mut r, work.max(gpu));
                let stamp = (machine.stamps && r.below(8) > 0).then_some((at * 2500 + frame / 2, gpu));
                if let Some(change) = resolution.frame(now, work, stamp, r.below(700) > 0) {
                    let bits = |x: f32| x.to_bits();
                    writeln!(
                        out, "{frame} {} {} {} {:?} {:?} {} {} {} {} {}", bits(change.from), bits(change.to), change.why.name(),
                        change.clock, change.gpu_ms.map(bits), bits(change.frame_ms), bits(change.work_ms),
                        bits(change.budget_ms), bits(change.refresh_ms), (change.area * 1e5).round(),
                    ).unwrap();
                }
            }
            writeln!(out, "{} {}", resolution.scale().to_bits(), resolution.refresh_ms().to_bits()).unwrap();
            if r.below(3) == 0 { resolution.restart(pick(&mut r, &[1.0f32, 1.25, 0.4])); }
        }
    }
}

fn levels(r: &mut Rng) -> Vec<Level> {
    (0..r.below(5)).map(|_| {
        let size = pick(r, &[256u32, 512, 1024, 2048, 4096]);
        Level { size, bytes: size as u64 * size as u64 * (1 + r.below(4) as u64) / 3 }
    }).collect()
}

fn sharpness(out: &mut String) {
    let mut r = Rng::seeded(6);
    for _ in 0..60 {
        let tuning = Tuning {
            ahead_s: pick(&mut r, &[0.5f32, 0.0, 1.0]), trend_s: pick(&mut r, &[0.25f32, 0.0, 1.0]),
            slack: pick(&mut r, &[0.25f32, 0.0]), dwell_ms: pick(&mut r, &[2000.0, 300.0, 0.0]),
            changes_per_s: pick(&mut r, &[4.0f32, 40.0]), burst: pick(&mut r, &[4.0f32, 1.0]), ..Tuning::default()
        };
        let (mut sharpness, mut now, budget) = (Sharpness::<u64>::new(), 0.0, r.below(120) as u64 * 1_000_000);
        let mut needs = [0.0f32; 24];
        for _ in 0..500 {
            now += eighths(&mut r, 60);
            let look = r.below(24) as u64;
            match r.below(12) {
                0..3 => sharpness.insert(look, levels(&mut r), now),
                3 if r.below(3) == 0 => sharpness.remove(&look),
                _ => {}
            }
            for need in &mut needs {
                match r.below(40) {
                    0 => *need = 0.0,
                    1 => *need = r.below(5000) as f32 + 0.5,
                    2..20 => *need *= 1.0625,
                    _ => *need *= 0.9375,
                }
            }
            for change in sharpness.plan(&tuning, budget, now, |look| needs[*look as usize]) {
                writeln!(out, "{} {} {} {}", change.key, change.from, change.to, change.size).unwrap();
            }
            for look in 0..24u64 {
                let Some((_, Some(to))) = sharpness.level(&look) else { continue };
                match r.below(12) {
                    0..3 => sharpness.done(&look, to, now),
                    3 => sharpness.abandon(&look),
                    _ => {}
                }
            }
            let s = sharpness.stats();
            writeln!(out, "{} {} {} {} {} {} {}", s.grown, s.shrunk, s.held, s.committed, s.peak, s.looks, s.soft).unwrap();
        }
    }
}

fn cells(out: &mut String) {
    let mut r = Rng::seeded(7);
    let mut at = |r: &mut Rng| (r.below(4000) as f32 - 2000.0) / 7.0;
    for _ in 0..1500 {
        let (eye, reach) = ([at(&mut r), at(&mut r), at(&mut r)], r.below(400) as f32 / 3.0);
        let grid = Grid { size: pick(&mut r, &[8, 16, 50, 64]) };
        for (corner, away) in grid.cells(eye, reach) {
            writeln!(out, "{} {} {}", grid.name(corner), away.to_bits(), grid.distance(corner, eye).to_bits()).unwrap();
        }
        let points = Points { points: (0..r.below(20)).map(|_| [at(&mut r), at(&mut r)]).collect(), margin: r.below(20) as f32 };
        for (i, away) in points.cells(eye, reach) { writeln!(out, "{} {}", points.name(i), away.to_bits()).unwrap(); }
        let reach = Reach::new(reach, at(&mut r));
        writeln!(out, "{} {}", reach.load.to_bits(), reach.drop.to_bits()).unwrap();
    }
}

const HAPPENED: [&str; 8] = ["state", "hit", "door", "correction", "correction", "error", "moved", "anomaly"];

fn happenings(r: &mut Rng, most: u32) -> Vec<Value> {
    (0..r.below(most + 1)).map(|_| {
        let cause = pick(r, &["misprediction", "misprediction", "disturbance"]);
        match pick(r, &HAPPENED) {
            "correction" => json!({ "kind": "correction", "cause": cause }),
            "error" => json!({ "kind": "error", "message": pick(r, &TEXTS) }),
            kind => json!({ "kind": kind, "x": 1 }),
        }
    }).collect()
}

fn walk(r: &mut Rng, from: [f32; 3], by: f32) -> [f32; 3] {
    from.map(|x| x + (r.below(65) as f32 - 32.0) / 32.0 * by)
}

fn anomalies(out: &mut String) {
    let vocabulary = Vocabulary { routine: &["state"], travels: &["moved"], errors: &["error"] };
    let mut r = Rng::seeded(8);
    for _ in 0..60 {
        let (mut anomalies, mut now, mut eye, mut own) = (Anomalies::new(vocabulary), 0.0, [0.0f32; 3], [0.0f32; 3]);
        let (mut frame, mut shake, mut slow, mut busy, mut stalled, mut dark) = (0u64, 0.0f32, 40, 1, false, 3);
        for _ in 0..1500 {
            if r.below(150) == 0 {
                shake = pick(&mut r, &[0.0f32, 0.05, 0.25]);
                slow = pick(&mut r, &[2, 40, 4000]);
                busy = pick(&mut r, &[0, 1, 4]);
                stalled = r.below(4) == 0;
                dark = pick(&mut r, &[2, 3, 60, 1000]);
            }
            let dt = if r.below(slow) == 0 { eighths(&mut r, 220) } else { 16.0 };
            now += dt;
            frame += if r.below(60) == 0 { 2 } else { 1 };
            let by = if r.below(200) == 0 { 9.0 } else { shake };
            eye = walk(&mut r, eye, by);
            let by = if r.below(300) == 0 { 4.0 } else { 0.0625 };
            own = walk(&mut r, own, by);
            let target = walk(&mut r, own, shake);
            let events = happenings(&mut r, busy);
            let glances: Vec<Glance> = (0..r.below(2)).map(|_| Glance {
                frame, mean: r.below(9) as f32 / 8.0,
                dark: if r.below(dark) == 0 { 1.0 } else { 0.25 }, bright: if r.below(400) == 0 { 0.98 } else { 0.0 },
            }).collect();
            let here = |r: &mut Rng, at: [f32; 3]| (r.below(50) > 0).then_some(at);
            let facts = Facts {
                now_ms: now, dt_ms: dt, playing: r.below(90) > 0, disturbed: r.below(400) == 0, eye: here(&mut r, eye),
                target: here(&mut r, target), own: here(&mut r, own), stalled, events: &events, glances: &glances,
            };
            for (kind, shown) in anomalies.observe(&facts) { writeln!(out, "{now} {kind} {shown}").unwrap(); }
        }
    }
}

fn summaries(out: &mut String) {
    let mut r = Rng::seeded(9);
    for _ in 0..2000 {
        let began = eighths(&mut r, 5000);
        let (mut load, mut now) = (Load::new(pick(&mut r, &["arrival", "journey"]), began), began);
        for _ in 0..r.below(40) {
            now += eighths(&mut r, 300) / 7.0;
            let ms = r.below(100_000) as f64 / 777.0 - 1.0;
            match r.below(4) {
                0 => load.reached(pick(&mut r, &["state", "map", "looks"]), now),
                1 => load.page(pick(&mut r, &["props", "steps", "ąę"]), ms),
                2 => {
                    let from = pick(&mut r, &[Source::Worker, Source::Memory, Source::Kept, Source::Server, Source::Page]);
                    load.job(pick(&mut r, &["chunk", "town"]), from, ms);
                }
                _ => load.frame(ms),
            }
        }
        writeln!(out, "{}", loads::flight_event(&load.summary(now))).unwrap();
    }
}

/// A flight log, from a thread of its own: its records are the thread's.
fn flights(out: &mut String) {
    for seed in 0..80 { out.push_str(&std::thread::spawn(move || flight_of(seed)).join().unwrap()); }
}

fn flight_of(seed: u64) -> String {
    let mut r = Rng::seeded(1000 + seed);
    let (mut now, mut laps, mut net, mut pace) = (eighths(&mut r, 900), Laps::default(), Network::default(), FramePace::default());
    let streamed = Rc::new(std::cell::RefCell::new(String::new()));
    if r.below(2) == 0 {
        let to = streamed.clone();
        let write = move |line: &str| { to.borrow_mut().push_str(line); to.borrow_mut().push('\n'); };
        flight::stream(20 + r.below(80) as usize, Box::new(move |line| write(line)));
    }
    flight::describe(object(&mut r, 2));
    let mut received = 0;
    for frame in 0..200u64 {
        let gap = eighths(&mut r, 60);
        now += gap;
        laps.start((r.below(9) > 0).then_some(now));
        for phase in ["net", "draw", "ui"] { laps.lap(phase, (r.below(9) > 0).then_some(now + eighths(&mut r, 9) / 3.0)); }
        for _ in 0..r.below(3) { flight::event(pick(&mut r, &["hit", "door"]), object(&mut r, 1)); }
        for _ in 0..r.below(3) {
            let arrival = Arrival { at: now - eighths(&mut r, 40) / 3.0, wire: r.below(5000) as usize };
            let travel = Travel { held_ms: r.below(400) as f32 / 9.0, link_ms: r.below(400) as f32 / 9.0 - 9.0 };
            net.state(now, arrival, travel, r.below(9000) as usize);
            let why: &[&str] = pick(&mut r, &[&[], &["a hit"], &["late", "a hit"]]);
            net.reconciled(now, r.below(5) as u64, (r.below(2) == 0).then_some(gap / 7.0), why);
        }
        if r.below(9) == 0 {
            let cause = pick(&mut r, &[Cause::Misprediction, Cause::Disturbance]);
            net.corrected(now, cause.name());
            let at = |r: &mut Rng| Vec3::new(r.below(9000) as f32 / 7.0, r.below(90) as f32 / 7.0, -(r.below(9000) as f32) / 7.0);
            flight::correction(&Correction { cause, tick: frame, predicted: at(&mut r), now: at(&mut r) });
        }
        let (rtt, held) = ((r.below(5) > 0).then_some(gap * 3.3), (r.below(5) > 0).then_some(gap / 3.3));
        net.report(now, rtt, held);
        received += r.below(9000) as u64;
        let gpu = (r.below(3) > 0).then_some((frame / 2, gap / 5.0));
        let closed = pace.tick(now, gap, laps.cpu_ms(), gpu, (r.below(9) > 0).then_some(received));
        let mut fields = object(&mut r, 2);
        fields["ms"] = laps.line().unwrap_or_default();
        if closed.is_some() {
            let round = |x: Option<f64>| x.map(|x| flight::round(x, 3));
            fields["pace"] =
                json!([pace.fps as f64, pace.worst_ms, round(pace.cpu), round(pace.gpu), round(pace.down), closed, pace.closed()]);
        }
        flight::frame(now, fields);
    }
    format!("{}{}\n{}\n", streamed.borrow(), flight::dump(), flight::dump_stopped("a \"trap\""))
}

/// A journal recorded, uploaded as it goes, and lived again.
fn journals(out: &mut String) {
    let mut r = Rng::seeded(11);
    for _ in 0..100 {
        journal::record(object(&mut r, 2), None);
        let mut now = 0.0;
        let mut lines = String::new();
        for _ in 0..60 {
            now += eighths(&mut r, 40);
            let (id, close) = (journal::connection(), pick(&mut r, &TEXTS));
            match r.below(12) {
                0 => journal::wire(id, journal::Wire::Open),
                1 => journal::wire(id, journal::Wire::Message { at: now, bytes: &bytes(&mut r, 40) }),
                2 => journal::wire(id, journal::Wire::Close(close)),
                3 => journal::mark("bug", object(&mut r, 1)),
                4 => {
                    if let Some((offset, text)) = journal::take_upload() {
                        writeln!(out, "upload {offset} {}", text.len()).unwrap();
                        let taken = r.below(3) > 0;
                        if taken { lines.push_str(&text); }
                        journal::uploaded(if taken { journal::Uploaded::Taken } else { journal::Uploaded::Retry });
                    }
                }
                _ => {
                    let _span = journal::span(pick(&mut r, &["frame", "frame", "call"]), || json!({ "now": now }));
                    for _ in 0..r.below(6) {
                        let (name, said) = (pick(&mut r, &["device", "veil", "keys"]), pick(&mut r, &NUMBERS));
                        let _: f64 = journal::tap(name, || said);
                    }
                    if r.below(3) == 0 { journal::check(value(&mut r, 1)); }
                }
            }
        }
        if let Some((_, text)) = journal::take_upload() { lines.push_str(&text); }
        out.push_str(&lines);
        journal::replay(Some("page".into()));
        for line in lines.lines() {
            let line: Value = serde_json::from_str(line).unwrap();
            if line["span"].is_null() { continue; }
            journal::enter(&line);
            for _ in 0..4 {
                let said: f64 = journal::tap(pick(&mut r, &["device", "veil", "keys"]), || 77.0);
                write!(out, "{} ", json!(said)).unwrap();
            }
            writeln!(out, "{}", journal::leave().is_some()).unwrap();
        }
    }
}

const PARTS: [(&str, fn(&mut String)); 12] = [
    ("keys", keys), ("numbers", numbers), ("index", index), ("pool", pool), ("caches", caches), ("resolution", resolution), ("sharpness", sharpness),
    ("cells", cells), ("anomalies", anomalies), ("summaries", summaries), ("flights", flights), ("journals", journals),
];

// ---- What the ones asked every frame cost ----

/// The quickest of a few goes, for each of `times`.
fn timed(what: &str, times: u32, mut work: impl FnMut()) {
    let best = (0..5).map(|_| { let began = Instant::now(); work(); began.elapsed() }).min().unwrap();
    println!("{what:<28} {:>9.1} ns", best.as_nanos() as f64 / times as f64);
}

fn cost() {
    timed("resolution, a frame", 200_000, || {
        let (mut r, mut resolution, mut now) = (Rng::seeded(1), Resolution::new(0.5, 1.0), 0.0);
        for frame in 0..200_000 {
            now += 7.0;
            let _ = resolution.frame(now, 2.0, Some((frame, 4.0 + r.below(8) as f64 / 8.0)), true);
        }
        assert!(resolution.scale() > 0.0);
    });
    timed("sharpness, 40 looks planned", 20_000, || {
        let (mut r, mut sharpness, mut now) = (Rng::seeded(1), Sharpness::<u64>::new(), 0.0);
        for look in 0..40 { sharpness.insert(look, [512u32, 1024, 2048].map(|size| Level { size, bytes: 9 * size as u64 }).into(), 0.0); }
        let needs: Vec<f32> = (0..64).map(|_| r.below(4000) as f32).collect();
        for tick in 0..20_000usize {
            now += 7.0;
            for change in sharpness.plan(&Tuning::default(), 60_000, now, |look| needs[(*look as usize + tick / 64) % 64]) {
                sharpness.done(&change.key, change.to, now);
            }
        }
        assert!(sharpness.stats().looks == 40);
    });
    timed("anomalies, a frame", 50_000, || {
        let mut anomalies = Anomalies::new(Vocabulary { routine: &["state"], travels: &["moved"], errors: &["error"] });
        let (mut r, mut now, mut found) = (Rng::seeded(1), 0.0, 0);
        let events = [json!({ "kind": "state" }), json!({ "kind": "hit" })];
        for frame in 0..50_000u64 {
            now += 7.0;
            let eye = [now as f32 / 900.0, r.below(8) as f32 / 900.0, 0.0];
            let glances = [Glance { frame, mean: 0.5, dark: 0.0, bright: 0.0 }];
            let facts = Facts {
                now_ms: now, dt_ms: 7.0, playing: true, disturbed: false, eye: Some(eye), target: Some([0.0; 3]), own: Some(eye),
                stalled: false, events: &events[..(frame % 2) as usize + 1], glances: &glances[..(frame % 5 / 4) as usize],
            };
            found += anomalies.observe(&facts).len();
        }
        assert!(found < 50_000);
    });
    timed("a cache's build, asked to had", 100_000, || {
        let (mut cache, mut now) = (Cache::new(false, 1 << 14), 0.0);
        for i in 0..100_000u32 {
            now += 7.0;
            let asker = format!("a{}", i % 64);
            cache.ask(&asker, Spec { content: format!("c{i}"), ..spec(i % 12, i as f64) }, now);
            assert!(cache.effects().len() < 9);
            cache.built(&format!("c{i}"), Ok(Rc::new(vec![1; 64])), Source::Worker, 1.0);
            assert!(cache.take(&asker).is_some());
        }
    });
    timed("a grid's cells, 45 of 16 m", 20_000, || {
        let (mut r, mut near) = (Rng::seeded(1), 0);
        for _ in 0..20_000 { near += Grid { size: 16 }.cells([r.below(999) as f32, 0.0, 3.0], 50.0).len(); }
        assert!(near > 0);
    });
    timed("a frame's line", 50_000, || {
        let mut r = Rng::seeded(1);
        flight::stream(3600, Box::new(|_| {}));
        for i in 0..50_000 {
            flight::event("hit", json!({ "by": 3, "damage": 12.5 }));
            let ms = json!({ "net": 0.12, "draw": 3.45, "ui": 0.4 });
            let at = [r.below(999) as f64 / 8.0, 1.5, 2.25];
            flight::frame(i as f64 * 7.0, json!({ "ms": ms, "fps": 144, "eye": at, "at": at, "dt": 6.94, "looks": 12, "map": "Mist Shore" }));
        }
    });
}

fn main() {
    let what = std::env::args().nth(1);
    if what.as_deref() == Some("cost") { return cost(); }
    for (name, part) in PARTS {
        let mut out = String::new();
        if what.as_deref().is_some_and(|what| what != name) { continue; }
        part(&mut out);
        let mut h = Fnv64::default();
        h.write(out.as_bytes());
        if what.is_some() { print!("{out}"); } else { println!("{name:<12} {:016x} {:>8} lines", h.finish(), out.lines().count()); }
    }
}
