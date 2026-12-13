//! integra's side of the `vfx.*` cases: what effects cost the CPU a frame (`integra_vfx::play`,
//! and `integra_render::VfxEmitter::expand` where the CPU expands a flipbook emitter's record).
//!
//! integra's effects are stateless: every particle is a closed-form function of the instance's
//! seed, its index and the age, so a frame is one evaluation, nothing is kept between frames, and
//! any age is reached at once. A flipbook emitter is handed to the renderer as one compact record
//! (`Output::compact`, what a game does) for the GPU to expand, or expanded on the CPU into a
//! sprite each (WebGL2's fallback, and `Output::compact = false`).
//!
//! - `vfx.records_*`, `vfx.expand_*`: one synthetic flipbook emitter with N live particles (the
//!   [`SWARM`] effect: movement with gravity and drag, size, alpha, glow, erosion and colour over
//!   its life, a flipbook frame over its life, spin): as a record only (what the CPU does when
//!   the GPU expands) and expanded on the CPU. The competitors (PlayCanvas's CPU particle updater,
//!   three.quarks) update and write out the same particles for one frame (`js/cases/vfx.mjs`,
//!   from [`fixture_json`]'s `vfx.swarm`).
//! - `vfx.seek_10k`: the frame one lifetime into a stream of 10k particles, from nothing: integra
//!   evaluates that age; a stateful system simulates every step up to it (PlayCanvas's own
//!   `prewarm`, three.quarks stepping at its prewarm rate).
//!
//! A game times its own effects with the same pieces ([`library_of`], [`play`], [`output`],
//! [`drawn`], [`counts`]): Shinobi Society's arena plays its Great Fireball and a siege of its
//! effects (`vfx.burst`, `vfx.siege*`, `vfx.weigh`, `vfx.price`).

use integra_vfx::{EffectId, Instance, Library, Output, Quality, Sources};
use serde_json::{Value, json};

use crate::{Agree, Case, Workload, fixture, param};

/// The quality the cases play at: the `High` preset (the GPU expands records there).
pub const QUALITY: Quality = Quality::High;
/// One 60 Hz frame.
pub const DT: f32 = 1.0 / 60.0;

/// The synthetic emitter of `vfx.records_*`, `vfx.expand_*` and `vfx.seek_10k`, every number of
/// it as the competitors' sides read it (`vfx.swarm`): a smoke flipbook's particles born in a
/// ball, thrown up within a cone, falling under gravity against drag, growing, fading in and out,
/// glowing and eroding, turning from fire to soot, playing their flipbook over their life and
/// spinning. One life for all (PlayCanvas has no other), so a stream of them holds `N` alive.
pub const SWARM: Swarm = Swarm {
    life: 2.0,
    radius: 0.4,
    speed: [1.5, 3.0],
    spread_deg: 60.0,
    gravity: [0.0, -4.0, 0.0],
    drag: 0.9,
    size: [0.4, 1.0, 1.3],
    size_random: [0.8, 1.2],
    alpha: [0.0, 1.0, 0.7, 0.0],
    glow: [1.5, 0.8, 0.0],
    erosion: [0.0, 0.1, 0.6],
    color: [[0.9, 0.45, 0.15], [0.08, 0.07, 0.06]],
    spin_deg: [0.0, 360.0],
    spin_rate_deg: [-30.0, 30.0],
    book: "smoke_puff",
    frames: 64,
    tiles: 8,
};

/// See [`SWARM`].
pub struct Swarm {
    pub life: f32,
    pub radius: f32,
    pub speed: [f32; 2],
    pub spread_deg: f32,
    pub gravity: [f32; 3],
    pub drag: f32,
    /// Evenly spaced keys over a life.
    pub size: [f32; 3],
    pub size_random: [f32; 2],
    pub alpha: [f32; 4],
    pub glow: [f32; 3],
    pub erosion: [f32; 3],
    /// At birth and at death.
    pub color: [[f32; 3]; 2],
    pub spin_deg: [f32; 2],
    pub spin_rate_deg: [f32; 2],
    /// Its flipbook (the bench's fixture, `vfx/textures/`), its frames and the tiles a side of its atlas.
    pub book: &'static str,
    pub frames: u32,
    pub tiles: u32,
}

impl Swarm {
    /// The effect file: one gameplay layer (never thinned), its burst of `n` at the start.
    fn effect(&self, n: usize) -> String {
        json!({
            "about": "The bench's synthetic emitter (bench/src/cases/vfx.rs, SWARM).",
            "duration": 2.5,
            "layers": [{
                "name": "swarm", "role": "gameplay", "kind": "sprites", "book": self.book, "ramp": "fire", "end": 0.05,
                "spawn": { "burst": n }, "life": self.life, "size": self.size, "size_random": self.size_random,
                "alpha": self.alpha, "glow": self.glow, "erosion": self.erosion, "frames": "life",
                "spin": self.spin_deg, "spin_rate": self.spin_rate_deg, "color": self.color,
                "shape": { "kind": "sphere", "radius": self.radius },
                "velocity": { "speed": self.speed, "direction": "up", "spread": self.spread_deg },
                "gravity": self.gravity, "drag": self.drag
            }]
        })
        .to_string()
    }

    fn json(&self) -> Value {
        json!({
            "life": self.life, "radius": self.radius, "speed": self.speed, "spread_deg": self.spread_deg,
            "gravity": self.gravity, "drag": self.drag, "size": self.size, "size_random": self.size_random,
            "alpha": self.alpha, "glow": self.glow, "erosion": self.erosion, "color": self.color,
            "spin_deg": self.spin_deg, "spin_rate_deg": self.spin_rate_deg, "frames": self.frames, "tiles": self.tiles,
        })
    }
}

pub fn cases() -> Vec<Case> {
    let mut cases = vec![Case {
        id: "vfx.seek_10k",
        title: "a stream of 10k particles one lifetime in, from nothing (stateless: one evaluation; stateful: simulate to it)",
        mechanism: "integra-vfx play + VfxEmitter::expand at any age",
        params: json!({ "particles": 10_000, "seconds": SWARM.life }),
        // Live particles: three.quarks's stream, spawned frame by frame, holds N within a
        // frame's spawns (under 1%).
        agree: Agree::Relative(0.02),
        integra: |p| Box::new(Synthetic::new(param(p, "particles"), Mode::Seek)),
    }];
    for (n, records, expand) in [
        (1_000, "vfx.records_1k", "vfx.expand_1k"),
        (10_000, "vfx.records_10k", "vfx.expand_10k"),
        (100_000, "vfx.records_100k", "vfx.expand_100k"),
    ] {
        cases.push(Case {
            id: records,
            title: "one emitter of N live flipbook particles, one frame, as the record the GPU expands (the CPU's whole share)",
            mechanism: "integra-vfx play (Output::compact)",
            params: json!({ "particles": n }),
            agree: Agree::Exact,
            integra: |p| Box::new(Synthetic::new(param(p, "particles"), Mode::Records)),
        });
        cases.push(Case {
            id: expand,
            title: "one emitter of N live flipbook particles, one frame, every particle worked out and written on the CPU",
            mechanism: "integra-vfx play + VfxEmitter::expand",
            params: json!({ "particles": n }),
            // Live particles (see vfx.seek_10k).
            agree: Agree::Relative(0.02),
            integra: |p| Box::new(Synthetic::new(param(p, "particles"), Mode::Expand)),
        });
    }
    cases
}

/// The synthetic emitter's numbers for the competitors' sides.
pub fn fixture_json(name: &str) -> Option<String> {
    (name == "vfx.swarm").then(|| SWARM.json().to_string())
}

/// A library of the ramps, `textures` and debris `pieces` (by name) that `read` reads (by its
/// path in an effect library's folder: `ramps.json`, `textures/<name>.json`,
/// `debris/<name>.json`), with `effects` (name, file text).
pub fn library_of(
    read: &dyn Fn(&str) -> String,
    effects: &[(&str, String)],
    textures: &[&str],
    pieces: &[&str],
) -> Library {
    let named = |dir: &str, names: &[&str]| -> Vec<(String, String)> {
        names.iter().map(|name| (name.to_string(), read(&format!("{dir}/{name}.json")))).collect()
    };
    let (textures, pieces) = (named("textures", textures), named("debris", pieces));
    let ramps = read("ramps.json");
    Library::parse(&Sources {
        textures: textures.iter().map(|(n, t)| (n.as_str(), t.as_bytes())).collect(),
        ramps: ramps.as_bytes(),
        effects: effects.iter().map(|(n, t)| (*n, t.as_bytes())).collect(),
        debris: pieces.iter().map(|(n, t)| (n.as_str(), t.as_bytes())).collect(),
    })
    .expect("the effect library parses")
}

/// What a frame's output holds that the renderer draws one by one: soft sprites (flipbook sprites
/// made here, particles, effect particles) and the candidates of the records it expands.
pub fn drawn(out: &Output) -> usize {
    out.sprites.len()
        + out.particles.len()
        + out.effects.len()
        + out.emitters.iter().map(|e| e.candidates().min(e.drawn) as usize).sum::<usize>()
}

/// What a frame's output holds, by kind: a workload's notes.
pub fn counts(out: &Output) -> Value {
    let ribbons = out.ribbons();
    json!({
        "sprites": out.sprites.len(), "particles": out.particles.len(), "effects": out.effects.len(),
        "emitters": out.emitters.len(),
        "emitted": out.emitters.iter().map(|e| e.candidates().min(e.drawn) as usize).sum::<usize>(),
        "ribbons": ribbons.len(), "ribbon_points": ribbons.iter().map(|r| r.points.len()).sum::<usize>(),
        "meshes": out.meshes.len(), "lights": out.lights.len(), "volumes": out.volumes.len(),
    })
}

/// An empty frame's output: flipbooks as records (`compact`) or expanded on the CPU, volumes drawn.
pub fn output(compact: bool) -> Output {
    let mut out = Output::default();
    out.compact = compact;
    out.volumetric = true;
    out
}

/// One instance of `effect` at `age`, seed 7, at the origin facing +z, into `out` at [`QUALITY`].
pub fn play(library: &Library, effect: EffectId, age: f32, out: &mut Output) {
    integra_vfx::play(library, &Instance::at(effect, 7, age, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]), QUALITY, out);
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The record only (the GPU expands it).
    Records,
    /// Expanded on the CPU, a frame later every run.
    Expand,
    /// Expanded on the CPU at an arbitrary age every run.
    Seek,
}

/// The ages a synthetic run is at: every particle alive (its burst at 0, one life of `SWARM.life`).
const FIRST: f32 = 0.25;
const LAST: f32 = 1.75;

struct Synthetic {
    library: Library,
    effect: EffectId,
    mode: Mode,
    run: u32,
    out: Output,
}

impl Synthetic {
    fn new(n: usize, mode: Mode) -> Synthetic {
        let read = |name: &str| fixture::text(&format!("vfx/{name}"));
        let library = library_of(&read, &[("swarm", SWARM.effect(n))], &[SWARM.book], &[]);
        let effect = library.id("swarm").expect("the synthetic effect");
        Synthetic { library, effect, mode, run: 0, out: output(mode == Mode::Records) }
    }

    fn age(&self) -> f32 {
        let frames = ((LAST - FIRST) / DT) as u32;
        match self.mode {
            Mode::Records | Mode::Expand => FIRST + (self.run % frames) as f32 * DT,
            // Anywhere, in no order (a golden-ratio walk over the span).
            Mode::Seek => FIRST + (self.run as f32 * 0.618_034).fract() * (LAST - FIRST),
        }
    }

    /// Where the particles of a steady stream of them are, on average (a stream holds every age of a
    /// life alike: the burst's particles averaged over 40 ages through it): the motion check the
    /// scoreboard shows beside the competitors'.
    fn mean_height(&self) -> f32 {
        let mut out = output(false);
        let (mut sum, mut count) = (0.0, 0);
        for k in 0..40 {
            out.clear();
            let age = (k as f32 + 0.5) / 40.0 * SWARM.life;
            integra_vfx::play(
                &self.library,
                &Instance::at(self.effect, 7, age, [0.0; 3], [0.0, 0.0, 1.0]),
                QUALITY,
                &mut out,
            );
            sum += out.sprites.iter().map(|s| s.position[1]).sum::<f32>();
            count += out.sprites.len();
        }
        sum / count as f32
    }
}

impl Workload for Synthetic {
    fn run(&mut self) -> f64 {
        let age = self.age();
        self.run = self.run.wrapping_add(1);
        self.out.clear();
        integra_vfx::play(
            &self.library,
            &Instance::at(self.effect, 7, age, [0.0; 3], [0.0, 0.0, 1.0]),
            QUALITY,
            &mut self.out,
        );
        drawn(&self.out) as f64
    }

    fn notes(&self) -> Option<Value> {
        Some(if self.mode == Mode::Records {
            json!({ "bytes_per_emitter": std::mem::size_of::<integra_render::VfxEmitter>() + std::mem::size_of::<integra_render::VfxRow>() })
        } else {
            json!({ "bytes_per_particle": std::mem::size_of::<integra_render::VfxSprite>(), "mean_height": self.mean_height() })
        })
    }
}
