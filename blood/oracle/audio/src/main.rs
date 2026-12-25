//! The audio engine's answers, as one hash each, for `audio/golden_tests.blood`: the same scenes, the
//! same bits. With a directory of sound data as its argument, what those files come to instead.
use audio::command::{self, Commands, Params};
use audio::ways::Bounds;
use audio::*;
use integra_math::{hash, random::Rng, vec};

/// The kernel's mathematics by the names the engine's sources are rewritten to call.
pub trait Kernel {
    fn k_sin(self) -> f32;
    fn k_cos(self) -> f32;
    fn k_tan(self) -> f32;
    fn k_acos(self) -> f32;
    fn k_exp(self) -> f32;
    fn k_exp2(self) -> f32;
    fn k_powf(self, e: f32) -> f32;
    fn k_tanh(self) -> f32;
}
impl Kernel for f32 {
    fn k_sin(self) -> f32 { integra_kernel::math::sin(self) }
    fn k_cos(self) -> f32 { integra_kernel::math::cos(self) }
    fn k_tan(self) -> f32 { integra_kernel::math::tan(self) }
    fn k_acos(self) -> f32 { integra_kernel::math::acos(self) }
    fn k_exp(self) -> f32 { integra_kernel::math::exp(self) }
    fn k_exp2(self) -> f32 { integra_kernel::math::powf(2.0, self) }
    fn k_powf(self, e: f32) -> f32 { integra_kernel::math::powf(self, e) }
    fn k_tanh(self) -> f32 { (self as f64).tanh() as f32 }
}
mod audio {
    include!(concat!(env!("OUT_DIR"), "/audio.rs"));
}

const HZ: f32 = 48_000.0;
struct H(hash::Fnv64);
impl H {
    fn new() -> H { H(hash::Fnv64::new()) }
    fn f(&mut self, x: f32) { self.0.write_u64(if x.is_nan() { 0x7fc0_0000 } else { x.to_bits() } as u64) }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn v(&mut self, v: [f32; 3]) { for x in v { self.f(x) } }
    fn s(&mut self, s: &str) { self.n(hash::fnv64(s.as_bytes())) }
    fn words(&mut self, w: &[u32]) { self.n(w.len() as u64); for &x in w { self.n(x as u64) } }
    fn all(&mut self, x: &[f32]) { for &x in x { self.f(x) } }
    fn way(&mut self, w: &Way) { self.f(w.muffle); self.f(w.longer); self.v(w.via.unwrap_or([-9.0; 3])) }
    fn done(self, name: &str) { println!("{name} 0x{:016x}", self.0.finish()) }
}

const RECIPES: [&str; 6] = [
    r#"{"length": 0.3, "loop": 0.05, "stereo": true, "peak": 0.8, "layers": [
        {"source": {"noise": "pink"}, "drive": 0.5, "pan": -0.3, "filter": {"lowpass": [4000, 300], "highpass": 50}},
        {"source": {"tone": {"wave": "saw", "freq": [200, 100], "fm": {"ratio": 2.7, "index": [0.4, 0.1]}}},
         "wobble": {"rate": 20, "depth": 0.3, "to": "pitch"}},
        {"source": {"crackle": {"rate": 400}}, "start": 0.002,
         "repeat": {"every": 0.1, "jitter": 0.2, "vary": 0.2, "fade": 0.8}},
        {"source": {"bubbles": {"rate": 80, "freq": [200, 800]}}, "pan": 0.4}]}"#,
    r#"{"length": 0.5, "layers": [
        {"source": {"noise": "brown"}, "gain": 0.7, "filter": {"bandpass": [300, 900], "q": 2.5}},
        {"source": {"noise": "white"}, "wobble": {"rate": 5, "depth": 0.5, "to": "cutoff"}, "filter": {"lowpass": 2000}}]}"#,
    r#"{"length": 0.25, "layers": [
        {"source": {"tone": {"wave": "sine", "freq": [110, 40]}}, "envelope": {"attack": 0.004, "decay": 0.2, "curve": 3}},
        {"source": {"tone": {"wave": "square", "freq": 330}}, "gain": 0.2, "start": 0.05, "length": 0.1},
        {"source": {"tone": {"wave": "triangle", "freq": [900, 200]}}, "wobble": {"rate": 9, "depth": 0.6}}]}"#,
    r#"{"length": 0.2, "layers": [{"source": {"noise": "white"}, "drive": 3, "envelope": {"attack": 0.01, "hold": 0.05, "decay": 0.1}}]}"#,
    r#"{"length": 1.0, "loop": 0.2, "layers": [
        {"source": {"noise": "pink"}, "filter": {"lowpass": 3000}},
        {"source": {"crackle": {"rate": 40}}, "filter": {"highpass": 900}},
        {"source": {"tone": {"wave": "saw", "freq": [90, 140]}}, "filter": {"lowpass": 800}, "gain": 0.3},
        {"source": {"bubbles": {"rate": 10, "freq": [300, 900]}}, "gain": 0.4}]}"#,
    r#"{"length": 0.1, "peak": 0.4, "layers": [{"source": {"crackle": {"rate": 90, "decay": 0.01}}, "repeat": {"every": 0.02}}]}"#,
];

const SCENE: &str = r#"{
    "buses": {"effects": {}, "ambience": {"volume": 0.7}, "impacts": {}, "interface": {"world": false}},
    "sounds": {
        "bed": {"recipe": "r", "bus": "ambience", "loop": true, "spatial": false, "priority": 90},
        "fire": {"recipe": "r", "bus": "effects", "loop": true, "travels": false, "pitch": [0.8, 1.2], "vary": 0.5, "variants": 3,
            "size": 1.5, "priority": 60},
        "swing": {"recipe": "r", "bus": "effects", "variants": 4, "travels": false, "peak": 0.2, "pitch": [0.9, 1.1], "max": 5,
            "rolloff": "linear", "far": 40},
        "hit": {"recipe": "r", "bus": "impacts", "variants": 4, "cooldown": 0.05, "vary": 0.3, "far": 120, "priority": 70,
            "doppler": 0.5, "reverb": 1.4, "duck": {"buses": {"ambience": 0.5}, "attack": 0.02, "hold": 0.2, "release": 0.3}},
        "boom": {"recipe": "r", "bus": "impacts", "near": 10, "far": 300, "priority": 200, "air": 2,
            "duck": {"buses": {"ambience": 0.8, "effects": 0.3}, "attack": 0.05, "hold": 0.1, "release": 0.2}},
        "tick": {"recipe": "r", "bus": "interface", "spatial": false}
    },
    "recipes": {"r": {"length": 1.0, "loop": 0.2, "layers": [{"source": {"noise": "white"}}]}},
    "events": {
        "tick": "tick",
        "blow": {"layers": [
            {"sound": "hit"}, {"sound": ["boom", "hit"], "delay": 0.1, "chance": 0.4, "volume": 0.6, "pitch": [0.7, 0.9]},
            {"sound": "swing", "within": [10, 20]}, {"sound": "boom", "beyond": [15, 30], "who": "others"},
            {"sound": "tick", "who": "mine", "pitch": 1.1}]},
        "swing": {"layers": [{"sound": "swing", "delay": 0.05}, {"sound": "swing", "pitch": 0.8}]}
    }
}"#;

/// A world of boxes with openings a plan knows.
#[derive(Default)]
struct Blocks { boxes: Vec<Bounds>, doors: Vec<Opening>, lines: u64, rays: u64 }

fn enters(b: &Bounds, o: [f32; 3], d: [f32; 3], near: f32, far: f32) -> Option<f32> {
    let (mut lo, mut hi) = (near, far);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if o[k] < b[0][k] || o[k] > b[1][k] { return None }
            continue;
        }
        let (a, c) = ((b[0][k] - o[k]) / d[k], (b[1][k] - o[k]) / d[k]);
        lo = lo.max(a.min(c));
        hi = hi.min(a.max(c));
        if lo > hi { return None }
    }
    Some(lo)
}

impl Surroundings for Blocks {
    fn line(&mut self, from: [f32; 3], to: [f32; 3]) -> f32 {
        self.lines += 1;
        let d = vec::sub(to, from);
        let m = 1e-3 / vec::length(d).max(1e-3);
        if self.boxes.iter().any(|b| enters(b, from, d, m, 1.0 - m).is_some()) { 1.0 } else { 0.0 }
    }
    fn ray(&mut self, from: [f32; 3], direction: [f32; 3], reach: f32) -> Option<f32> {
        self.rays += 1;
        self.boxes.iter().filter_map(|b| enters(b, from, direction, 0.0, reach)).reduce(f32::min)
    }
    fn openings(&mut self, _: [f32; 3], _: f32, each: &mut dyn FnMut(Opening)) { self.doors.iter().for_each(|&o| each(o)) }
}

/// A roofed street of walls across it with a gap in each, every other one's known as a doorway.
fn street() -> Blocks {
    let mut w = Blocks { boxes: vec![[[-40.0, 2.0, -40.0], [40.0, 3.0, 40.0]]], ..Blocks::default() };
    for k in 0..8 {
        let z = -20.0 + k as f32 * 5.0;
        w.boxes.push([[-40.0, -2.0, z], [-1.0, 2.0, z + 0.4]]);
        w.boxes.push([[1.0, -2.0, z], [40.0, 2.0, z + 0.4]]);
        if k % 2 == 0 { w.doors.push(Opening { hole: [[-1.0, -2.0, z], [1.0, 2.0, z + 0.4]], room: None }) }
    }
    w
}

/// A few hundred frames of a busy game: every frame's commands, which are also played by a mixer if one is
/// given.
fn game(name: &str, mut world: Blocks, seed: u64, settings: Settings, mut mixer: Option<Mixer>) {
    let library: Library = serde_json::from_str(SCENE).unwrap();
    let mut a = Audio::new(Bank::new(library).unwrap(), HZ, settings);
    let samples = a.bank().samples().len() as u32;
    for id in 0..samples {
        a.loaded(id, 24_000 + id as usize * 700, if id % 2 == 0 { HZ } else { 44_100.0 });
        if let Some(m) = &mut mixer {
            let mut r = Rng::seeded(id as u64);
            let channels = 1 + (id % 3 == 0) as u8;
            let n = (24_000 + id as usize * 700) * channels as usize;
            m.load(id, Pcm { channels, rate: if id % 2 == 0 { HZ } else { 44_100.0 }, data: (0..n).map(|_| r.range(-0.5, 0.5)).collect() });
        }
    }
    let sound = |a: &Audio, n: &str| a.bank().sound(n).unwrap();
    let mut r = Rng::seeded(seed);
    let (mut h, mut heard) = (H::new(), H::new());
    let (mut left, mut right) = (vec![0.0; 800], vec![0.0; 800]);
    for f in 0..600u32 {
        let t = f as f32 / 60.0;
        let eye = [(t * 0.7).k_sin() * 9.0, 0.3, 4.0 - t * 2.0];
        a.listen(Listener::looking(eye, [r.range(-1.0, 1.0), 0.0, -30.0], [(t * 0.7).k_cos() * 6.3, 0.0, -2.0]));
        a.hold(1, sound(&a, "bed"), Emit::flat());
        for k in 0..14u64 {
            if (f as u64 / 40 + k) % 5 == 0 { continue }
            let q = k as f32 * 1.7;
            a.hold(10 + k, sound(&a, "fire"), Emit::at([q.k_cos() * (3.0 + q), 0.0, q.k_sin() * (3.0 + q) - 4.0]).volume(0.4 + 0.1 * (k % 4) as f32));
        }
        let at = [r.range(-20.0, 20.0), r.range(-1.0, 1.0), r.range(-20.0, 20.0)];
        let moving = [r.range(-9.0, 9.0), 0.0, r.range(-9.0, 9.0)];
        let mut emit = Emit::at(at).moving(moving).volume(r.range(0.3, 1.5)).pitch(r.range(0.8, 1.2));
        emit.mine = r.below(3) == 0;
        match r.below(9) {
            0 => h.n(a.play_event("blow", emit) as u64),
            1 => h.n(a.play_event_toward("swing", emit, r.range(-0.3, 0.5)) as u64),
            2 => h.n(a.play_event_within("blow", emit, 0.2) as u64),
            3 => { let s = sound(&a, "hit"); h.n(a.play(s, emit) as u64); h.n(a.play(s, emit) as u64) }
            4 => { let s = sound(&a, "boom"); h.n(a.play(s, emit.volume(0.5)) as u64) }
            5 => h.n(a.play_event("tick", Emit::flat()) as u64),
            _ => {}
        }
        match f {
            100 => a.muffle(Muffle { cutoff_hz: 500.0, gain: 0.5, attack: 0.05, hold: 0.1, release: 0.2 }),
            160 => a.set_pace(0.4),
            220 => a.set_pace(1.0),
            240 => a.set_world(3000.0, 0.8),
            260 => a.unload(samples / 2),
            300 => { a.loaded(samples / 2, 30_000, HZ); if let Some(m) = &mut mixer { m.load(samples / 2, Pcm { channels: 1, rate: HZ, data: vec![0.25; 30_000] }) } }
            320 => a.set_volume("effects", 0.6),
            340 => a.set_master(0.9),
            360 => a.relocate(),
            400 => a.set_settings(Settings { voices: 9, ..settings }),
            450 => a.set_settings(settings),
            500 => a.hush(0.2),
            _ => {}
        }
        a.update(if f % 50 == 49 { 0.1 } else { 1.0 / 60.0 }, &mut world);
        let words = a.take_commands().to_vec();
        h.words(&words);
        let s = a.stats();
        for n in [s.mixed, s.silent, s.waiting, s.words, s.asked, s.lines, s.rays, s.gathers] { h.n(n as u64) }
        for n in [s.refused, s.merged, s.stolen] { h.n(n) }
        for k in 10..24 { if let Some(w) = a.way(k) { h.way(&w) } }
        h.f(a.probe().open());
        h.f(a.lead("swing"));
        if let Some(m) = &mut mixer {
            m.apply(&words);
            let n = if f % 7 == 3 { 511 } else { 800 };
            m.render(&mut left[..n], &mut right[..n]);
            heard.all(&left[..n]);
            heard.all(&right[..n]);
            if f % 60 == 59 { let s = m.take_stats(); heard.n(s.voices as u64); heard.f(s.peak); heard.f(s.limited) }
        }
    }
    h.n(world.lines);
    h.n(world.rays);
    h.done(name);
    if mixer.is_some() { heard.done(&format!("{name}_mix")) }
}

fn main() {
    if let Some(dir) = std::env::args().nth(1) { return data(std::path::Path::new(&dir)) }
    for (i, text) in RECIPES.iter().enumerate() {
        let recipe: Recipe = serde_json::from_str(text).unwrap();
        recipe.check().unwrap();
        let mut h = H::new();
        for (seed, rate) in [(1u64, HZ), (77, 44_100.0)] {
            let pcm = synth::render(&recipe, seed, rate);
            h.n(pcm.channels as u64);
            h.all(&pcm.data);
        }
        h.done(&format!("recipe{i}"));
    }
    let mut r = Rng::seeded(5);
    let mut h = H::new();
    let p = |r: &mut Rng, k: f32| [r.range(-k, k), r.range(-k, k), r.range(-k, k)];
    for i in 0..50_000 {
        let listener = Listener::looking(p(&mut r, 9.0), p(&mut r, 9.0), p(&mut r, 20.0));
        let shape = Shape {
            near: r.range(0.5, 5.0), far: r.range(5.0, 90.0), rolloff: if r.below(2) == 0 { Rolloff::Inverse } else { Rolloff::Linear },
            size: if r.below(2) == 0 { 0.0 } else { r.range(0.0, 4.0) }, doppler: r.unit() * 2.0, air: r.unit() * 3.0,
        };
        let at = if i % 50 == 0 { listener.position } else { p(&mut r, 60.0) };
        let way = if r.below(2) == 0 { Way::OPEN } else { Way { muffle: r.unit(), via: (r.below(2) == 0).then(|| p(&mut r, 20.0)), longer: r.range(0.0, 9.0) } };
        let s = spatial::hear(&listener, at, p(&mut r, 90.0), &shape, &way);
        h.f(s.cutoff);
        for e in 0..2 { h.f(s.gain[e]); h.f(s.delay[e]); h.f(s.highs[e]) }
        h.f(s.pitch); h.f(s.distance); h.f(s.attenuation);
        h.f(spatial::attenuation(&shape, r.range(0.0, 99.0)));
    }
    h.done("hear");
    game("plain", Blocks::default(), 3, Settings::default(), Some(Mixer::new(HZ)));
    game("street", street(), 4, Settings::default(), Some(Mixer::new(44_100.0)));
    game("crowded", street(), 5, Settings { voices: 12, most: 18, occlusion_lines: 9, ring_rays: 9, ..Settings::default() }, None);
    // A file another encoder made: what the port's decoder must read.
    let pcm: Vec<i16> = (0..3000).map(|i| { let t = i as f32 / 40.0; (t.k_sin() * 9000.0 + ((i * 7919) % 41) as f32) as i16 }).collect();
    let file = flac::encode(&pcm, 2, 44_100).unwrap();
    println!("flac {} bytes", file.len());
    println!("{}", file.iter().map(|b| format!("{b:02x}")).collect::<String>());
}

/// What every file of sound data comes to: its fields, then all of them merged and checked by a bank that
/// knows every recording they name.
fn data(dir: &std::path::Path) {
    let mut files = Vec::new();
    for d in [dir.to_path_buf(), dir.join("skills"), dir.join("monsters")] {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|e| e == "json") { files.push(p) }
        }
    }
    files.sort_by_key(|p| p.strip_prefix(dir).unwrap().to_str().unwrap().to_owned());
    let mut all = Library::default();
    for p in &files {
        let library: Library = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        all.merge(library).unwrap();
    }
    let mut h = H::new();
    for (name, d) in &all.sounds {
        h.s(name); h.s(&d.bus); h.n(d.recordings.len() as u64);
        for r in &d.recordings { h.s(r); all.recordings.insert(r.clone(), Recorded { channels: 1, rate: HZ, frames: 9_600_000 }); }
        for x in [d.volume, d.pitch[0], d.pitch[1], d.vary, d.near, d.far, d.size, d.doppler, d.air, d.cooldown, d.peak, d.reverb] { h.f(x) }
        h.n(d.looping as u64); h.n(d.spatial as u64); h.n(d.travels as u64); h.n(d.priority as u64); h.n(d.max as u64);
        h.n((d.rolloff == Rolloff::Linear) as u64);
        if let Some(k) = &d.duck { h.f(k.attack); h.f(k.hold); h.f(k.release); for (b, x) in &k.buses { h.s(b); h.f(*x) } }
    }
    println!("{} files, {} sounds, {} events", files.len(), all.sounds.len(), all.events.len());
    let bank = Bank::new(all).unwrap();
    for (n, b) in bank.buses() { h.s(n); h.n(b.world as u64); h.f(b.volume) }
    let k = bank.hearing();
    for x in [k.wall, k.edge, k.corner, k.bend, k.keep] { h.f(x) }
    h.n(bank.samples().len() as u64);
    let mut names: Vec<&str> = bank.events().collect();
    names.sort();
    for name in names {
        h.s(name);
        for s in bank.event(name) { h.n(s.0 as u64) }
        for l in bank.layers(name) {
            for x in [l.delay, l.volume, l.pitch[0], l.pitch[1], l.chance, l.reach(12.0), l.reach(70.0)] { h.f(x) }
            h.n(l.who.hears(true) as u64); h.n(l.who.hears(false) as u64);
        }
    }
    h.done("data");
}
