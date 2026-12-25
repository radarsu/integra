//! What audio costs: `cargo bench -p integra-audio --bench mix`.
//!
//! - **The mixer**: 48 voices placed in space (each ear delayed and filtered), every one moving
//!   (its parameters sent anew every 16 ms, as a frame does), the reverb and the world filter
//!   on, for 20 seconds of 48 kHz audio. Reported as the share of real time it takes (what the
//!   audio thread spends of each second), held to [`MIX_BUDGET`].
//! - **The director**: 300 voices at once (48 mixed, the rest followed silently), a frame's work
//!   (hearing, the ways asked about, ranking, commands), held to [`DIRECTOR_BUDGET_MS`]: once with
//!   lines only (a tenth of them walled), once in a roofed street of walls with a doorway in each,
//!   where the ways round are found (lines past edges, doorways, the ring of rays round the
//!   listener), its lines and rays a frame reported (the world's answers cost the game's own time:
//!   here boxes, cheap).
//! - **Making sounds**: a second of a four-layer recipe, as the game makes its samples while it
//!   loads.
//! - **Naming events**: a frame of 200 shots in the air each naming its flight by a chain of
//!   four names (its skill's, its shooter's kind's, its element's, any shot's) in a bank of 900
//!   events, worked out by [`Bank::resolve`] against each name built as text and looked up.
//!
//! Budgets are for a release build on a desktop core; the browser's WebAssembly runs the same
//! code a little slower.

use std::time::Instant;

use integra_audio::command::{Commands, LOOP, Params, SPATIAL};
use integra_audio::{
    Audio, Bank, Chain, Emit, Library, Lines, Listener, Mixer, Opening, Pcm, Recipe, Settings, Surroundings, synth,
};

/// The mixer's share of real time at most.
const MIX_BUDGET: f64 = 0.04;
/// A director frame at most, milliseconds.
const DIRECTOR_BUDGET_MS: f64 = 0.5;

const RATE: f32 = 48_000.0;

fn main() {
    let recipe: Recipe = serde_json::from_str(
        r#"{ "length": 1.0, "loop": 0.2, "layers": [
            { "source": { "noise": "pink" }, "filter": { "lowpass": 3000 } },
            { "source": { "crackle": { "rate": 40 } }, "filter": { "highpass": 900 } },
            { "source": { "tone": { "wave": "saw", "freq": [90, 140] } }, "filter": { "lowpass": 800 }, "gain": 0.3 },
            { "source": { "bubbles": { "rate": 10, "freq": [300, 900] } }, "gain": 0.4 } ] }"#,
    )
    .unwrap();

    // Making sounds.
    let start = Instant::now();
    let mut made = 0;
    while start.elapsed().as_secs_f64() < 0.5 {
        std::hint::black_box(synth::render(&recipe, made, RATE));
        made += 1;
    }
    let per = start.elapsed().as_secs_f64() * 1000.0 / made as f64;
    println!("synth: a second of a four-layer recipe in {per:.2} ms");

    // The mixer.
    let pcm: Pcm = synth::render(&recipe, 1, RATE);
    let mut mixer = Mixer::new(RATE);
    for id in 0..8 {
        mixer.load(id, synth::render(&recipe, id as u64, RATE));
    }
    let mut c = Commands::default();
    c.reverb(1.6, 0.4, 0.3);
    c.world(6_000.0, 1.0);
    let voice = |i: u32, t: f32| {
        let a = t * 0.7 + i as f32;
        Params {
            rate: 0.9 + 0.2 * ((i as f32 * 0.37 + t).sin() * 0.5 + 0.5),
            gain: [0.05 + 0.05 * a.cos().abs(), 0.05 + 0.05 * a.sin().abs()],
            delay: [0.0003 * (1.0 + a.cos()), 0.0003 * (1.0 + a.sin())],
            cutoff: 3_000.0 + 2_000.0 * a.cos(),
            highs: [1.0 + 0.8 * a.cos(), 1.0 + 0.8 * a.sin()],
            send: 0.3,
        }
    };
    for i in 0..48 {
        c.play(i, i % 8, 0, LOOP | SPATIAL, (i * 997) as f32 % pcm.frames() as f32, 0.0, &voice(i, 0.0));
    }
    mixer.apply(&c.words);
    let seconds = 20.0;
    let frame = (RATE / 60.0) as usize;
    let (mut left, mut right) = (vec![0.0; frame], vec![0.0; frame]);
    let frames = (seconds * 60.0) as usize;
    let start = Instant::now();
    for f in 0..frames {
        c.clear();
        for i in 0..48 {
            c.set(i, &voice(i, f as f32 / 60.0));
        }
        mixer.apply(&c.words);
        mixer.render(&mut left, &mut right);
        std::hint::black_box((&left, &right));
    }
    let share = start.elapsed().as_secs_f64() / seconds;
    println!("mixer: 48 moving voices in space, reverb, world filter: {:.2}% of real time", share * 100.0);

    // The director.
    let library: Library = serde_json::from_str(
        r#"{ "buses": { "effects": {} }, "sounds": {
            "a": { "recipe": "r", "bus": "effects", "far": 80, "variants": 4, "loop": true } },
            "recipes": { "r": { "length": 1.0, "loop": 0.2, "layers": [ { "source": { "noise": "white" } } ] } } }"#,
    )
    .unwrap();
    let bank = Bank::new(library).unwrap();
    let sound = bank.sound("a").unwrap();
    let mut audio = Audio::new(bank, RATE, Settings { voices: 48, most: 300, ..Settings::default() });
    for id in 0..4 {
        audio.loaded(id, 48_000, RATE);
    }
    let mut walls = Lines(|a: [f32; 3], b: [f32; 3]| if (a[0] - b[0]).abs() > 30.0 { 1.0 } else { 0.0 });
    let updates = 2_000;
    let start = Instant::now();
    for f in 0..updates {
        let t = f as f32 / 60.0;
        audio.listen(Listener { position: [t.sin() * 10.0, 1.7, t.cos() * 10.0], ..Listener::default() });
        for k in 0..300u64 {
            let a = k as f32 * 0.618 + t * 0.2;
            let at = [a.cos() * (5.0 + k as f32 * 0.25), 1.0, a.sin() * (5.0 + k as f32 * 0.25)];
            audio.hold(k, sound, Emit::at(at).moving([a.sin(), 0.0, -a.cos()]));
        }
        audio.update(1.0 / 60.0, &mut walls);
        std::hint::black_box(audio.take_commands());
    }
    let per = start.elapsed().as_secs_f64() * 1000.0 / updates as f64;
    let stats = audio.stats();
    assert_eq!(stats.mixed + stats.silent + stats.waiting, 300);
    assert_eq!(stats.refused, 0);
    println!("director: 300 held voices ({} mixed, {} silent), a frame in {per:.3} ms", stats.mixed, stats.silent);
    let ways = ways_round(&library_of_one());

    naming();

    let mut broken = Vec::new();
    if share > MIX_BUDGET {
        broken.push(format!("the mixer takes {:.2}% of real time (budget {:.0}%)", share * 100.0, MIX_BUDGET * 100.0));
    }
    if per > DIRECTOR_BUDGET_MS {
        broken.push(format!("a director frame takes {per:.3} ms (budget {DIRECTOR_BUDGET_MS} ms)"));
    }
    if ways > DIRECTOR_BUDGET_MS {
        broken.push(format!("a director frame finding ways takes {ways:.3} ms (budget {DIRECTOR_BUDGET_MS} ms)"));
    }
    if !broken.is_empty() && !cfg!(debug_assertions) {
        eprintln!("over budget: {}", broken.join("; "));
        std::process::exit(1);
    }
}

/// What naming a frame's shots' flights costs: by chains resolved once ([`Bank::resolve`]), against
/// each name built as text and looked up, most particular first (as a game did by hand).
fn naming() {
    const SKILLS: usize = 300;
    let mut events = serde_json::Map::new();
    for s in 0..SKILLS {
        for phase in ["launch", "hit"] {
            events.insert(format!("shot.skill-{s}.{phase}"), "a".into());
        }
        if s % 3 == 0 {
            events.insert(format!("shot.skill-{s}.fly"), "a".into());
        }
    }
    for e in ["fire", "water", "earth", "wind", "lightning"] {
        events.insert(format!("shot.{e}.fly"), "a".into());
    }
    let library: Library = serde_json::from_value(serde_json::json!({
        "buses": { "effects": {} },
        "sounds": { "a": { "recipe": "r", "bus": "effects" } },
        "recipes": { "r": { "length": 0.2, "layers": [ { "source": { "noise": "white" } } ] } },
        "events": events
    }))
    .unwrap();
    let bank = Bank::new(library).unwrap();
    let shots: Vec<(String, Option<&str>, &str)> = (0..200)
        .map(|k| (format!("skill-{}", k * 7 % SKILLS), (k % 5 == 0).then_some("wolf"), ["fire", "water", "stone"][k % 3]))
        .collect();
    let frames = 2_000;
    let waiting = |_: &str| false;
    let start = Instant::now();
    let mut found = 0;
    for _ in 0..frames {
        for (skill, kind, element) in &shots {
            let mut chain = Chain::of(&["shot", skill, "fly"]);
            if let Some(kind) = kind {
                chain.push(&["shot", kind, "fly"]);
            }
            let chain = chain.or(&["shot", element, "fly"]);
            found += bank.resolve(&chain, waiting).event().is_some() as usize;
        }
    }
    let resolved = start.elapsed().as_secs_f64() * 1e6 / frames as f64;
    let start = Instant::now();
    let mut built = 0;
    for _ in 0..frames {
        for (skill, kind, element) in &shots {
            let key = [Some(format!("shot.{skill}.fly")), kind.map(|k| format!("shot.{k}.fly")), Some(format!("shot.{element}.fly"))]
                .into_iter()
                .flatten()
                .find(|key| bank.names(key) || waiting(key));
            built += key.is_some_and(|key| bank.key(&key).is_some()) as usize;
        }
    }
    let by_text = start.elapsed().as_secs_f64() * 1e6 / frames as f64;
    assert_eq!(found, built);
    println!("naming: 200 shots' flights a frame by resolved chains in {resolved:.1} us, by names built and looked up in {by_text:.1} us");
}

/// The director's one looping sound.
fn library_of_one() -> Library {
    serde_json::from_str(
        r#"{ "buses": { "effects": {} }, "sounds": {
            "a": { "recipe": "r", "bus": "effects", "far": 80, "variants": 4, "loop": true } },
            "recipes": { "r": { "length": 1.0, "loop": 0.2, "layers": [ { "source": { "noise": "white" } } ] } } }"#,
    )
    .unwrap()
}

/// A roofed street of walls across it, each with a doorway: boxes.
struct Street {
    boxes: Vec<[[f32; 3]; 2]>,
    doors: Vec<Opening>,
    lines: usize,
    rays: usize,
}

fn crosses(b: &[[f32; 3]; 2], o: [f32; 3], d: [f32; 3], near: f32, far: f32) -> Option<f32> {
    let (mut lo, mut hi) = (near, far);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if o[k] < b[0][k] || o[k] > b[1][k] {
                return None;
            }
            continue;
        }
        let (a, c) = ((b[0][k] - o[k]) / d[k], (b[1][k] - o[k]) / d[k]);
        lo = lo.max(a.min(c));
        hi = hi.min(a.max(c));
        if lo > hi {
            return None;
        }
    }
    Some(lo)
}

impl Surroundings for Street {
    fn line(&mut self, from: [f32; 3], to: [f32; 3]) -> f32 {
        self.lines += 1;
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        if self.boxes.iter().any(|b| crosses(b, from, d, 1e-3, 1.0 - 1e-3).is_some()) { 1.0 } else { 0.0 }
    }

    fn ray(&mut self, from: [f32; 3], direction: [f32; 3], reach: f32) -> Option<f32> {
        self.rays += 1;
        self.boxes.iter().filter_map(|b| crosses(b, from, direction, 0.0, reach)).reduce(f32::min)
    }

    fn openings(&mut self, _: [f32; 3], _: f32, each: &mut dyn FnMut(Opening)) {
        self.doors.iter().for_each(|&o| each(o));
    }
}

/// 300 voices on both sides of a roofed street's walls, the listener walking along it: a frame's
/// work in milliseconds.
fn ways_round(library: &Library) -> f64 {
    let mut boxes = vec![[[-60.0, 2.0, -60.0], [60.0, 3.0, 60.0]]];
    let mut doors = Vec::new();
    for k in 0..10 {
        let z = -30.0 + k as f32 * 6.0;
        boxes.push([[-60.0, -2.0, z], [-1.0, 2.0, z + 0.4]]);
        boxes.push([[1.0, -2.0, z], [60.0, 2.0, z + 0.4]]);
        doors.push(Opening { hole: [[-1.0, -2.0, z], [1.0, 2.0, z + 0.4]], room: None });
    }
    let mut street = Street { boxes, doors, lines: 0, rays: 0 };
    let bank = Bank::new(library.clone()).unwrap();
    let sound = bank.sound("a").unwrap();
    let mut audio = Audio::new(bank, RATE, Settings { voices: 48, most: 300, ..Settings::default() });
    for id in 0..4 {
        audio.loaded(id, 48_000, RATE);
    }
    let frame = |audio: &mut Audio, street: &mut Street, f: usize| {
        let t = f as f32 / 60.0;
        audio.listen(Listener {
            position: [(t * 0.4).sin() * 6.0, 0.0, (t * 0.25).sin() * 20.0],
            ..Listener::default()
        });
        for k in 0..300u64 {
            let a = k as f32 * 0.618 + t * 0.1;
            audio.hold(k, sound, Emit::at([a.cos() * 25.0, 0.0, -28.0 + (k % 56) as f32]));
        }
        audio.update(1.0 / 60.0, street);
        std::hint::black_box(audio.take_commands());
    };
    for f in 0..200 {
        frame(&mut audio, &mut street, f);
    }
    street.lines = 0;
    street.rays = 0;
    let updates = 2_000;
    let start = Instant::now();
    for f in 0..updates {
        frame(&mut audio, &mut street, 200 + f);
    }
    let per = start.elapsed().as_secs_f64() * 1000.0 / updates as f64;
    println!(
        "director finding ways: 300 held voices in a roofed street of walls and doorways, a frame in {per:.3} ms, \
         {:.1} lines and {:.1} rays a frame",
        street.lines as f64 / updates as f64,
        street.rays as f64 / updates as f64
    );
    per
}
