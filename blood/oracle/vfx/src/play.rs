//! What every effect of the game hands the renderer over its whole life at 60 Hz, played every way there is ([`WAYS`]).
use integra_vfx::{Body, Effect, EffectId, Inputs, Instance, Library, Output, Quality, Value};
use integra_kernel::math::{cos, sin};

/// A way to play an effect: its name, the qualities it is played at, and what is set of it (`the port's Way`).
pub struct Way {
    name: &'static str,
    qualities: &'static [Quality],
    /// Moving along a path over uneven ground, on a body, aimed, in a wind, its inputs set.
    moves: bool,
    /// Records, volumes, fog, decals and simulation the renderer's.
    all: bool,
    gpu: bool,
    volumes: f32,
    keep: f32,
    scale: f32,
    /// Let go at this share of its life (1: never).
    until: f32,
    flashing: Option<f32>,
}
pub const WAYS: [Way; 4] = [
    Way { name: "still", qualities: &Quality::ALL, moves: false, all: false, gpu: false, volumes: 1.0, keep: 1.0, scale: 1.0, until: 1.0, flashing: None },
    Way { name: "moving", qualities: &Quality::ALL, moves: true, all: true, gpu: false, volumes: 1.0, keep: 0.8, scale: 1.3, until: 1.0, flashing: None },
    Way { name: "handed", qualities: &[Quality::High, Quality::Max], moves: true, all: true, gpu: true, volumes: 0.4, keep: 1.0, scale: 0.8, until: 1.0, flashing: None },
    Way { name: "let_go", qualities: &[Quality::Low, Quality::High], moves: false, all: true, gpu: false, volumes: 0.5, keep: 0.5, scale: 1.0, until: 0.45, flashing: Some(0.3) },
];
/// The most seconds of an effect played.
const LONGEST: f32 = 4.0;

/// The words of what is handed over, hashed (FNV-1a over 32-bit words, both zeros alike).
pub struct Digest(pub u64, pub Option<Vec<u32>>);
impl Digest {
    pub fn new() -> Digest {
        Digest(0xcbf2_9ce4_8422_2325, None)
    }
    pub fn word(&mut self, w: u32) {
        let w = if w == 0x8000_0000 { 0 } else { w };
        self.0 = (self.0 ^ w as u64).wrapping_mul(0x0000_0100_0000_01b3);
        if let Some(words) = &mut self.1 {
            words.push(w);
        }
    }
    fn f(&mut self, xs: &[f32]) {
        for x in xs {
            self.word(x.to_bits());
        }
    }
    fn pods<T: bytemuck::Pod>(&mut self, what: &str, list: &[T]) {
        self.list(what, list, |d, x| {
            for w in bytemuck::bytes_of(x).chunks_exact(4) {
                d.word(u32::from_le_bytes(w.try_into().unwrap()));
            }
        });
    }
    fn list<T>(&mut self, what: &str, list: &[T], each: impl Fn(&mut Digest, &T)) {
        self.word(list.len() as u32);
        for (i, x) in list.iter().enumerate() {
            if self.1.is_some() {
                self.1 = Some(Vec::new());
            }
            each(self, x);
            if let Some(words) = &self.1 {
                let words: Vec<String> = words.iter().map(|w| format!("{w:08x}")).collect();
                println!("{what} {i} {}", words.join(" "));
            }
        }
    }
}

fn frame(d: &mut Digest, out: &Output) {
    d.pods("particle", &out.particles);
    d.pods("effect", &out.effects);
    d.pods("sprite", &out.sprites);
    d.pods("emitter", &out.emitters);
    d.pods("row", &out.rows);
    let ribbons = out.ribbons();
    d.list("ribbon", &ribbons, |d, r| {
        d.word(r.points.len() as u32);
        d.word(r.material);
        d.f(&r.normal);
        for p in r.points {
            d.f(&p.position);
            d.f(&[p.width]);
            d.f(&p.color);
            d.f(&[p.u]);
        }
    });
    d.pods("mesh", &out.meshes);
    d.list("light", &out.lights, |d, l| {
        d.f(&l.position);
        d.f(&[l.radius]);
        d.f(&l.color);
        d.f(&[l.intensity]);
    });
    d.pods("material", &out.materials);
    d.pods("fog", &out.fog);
    d.pods("volume", &out.volumes);
    d.list("debris", &out.debris, |d, x| {
        d.word(x.piece);
        d.word(x.level);
        for w in bytemuck::bytes_of(&x.instance).chunks_exact(4) {
            d.word(u32::from_le_bytes(w.try_into().unwrap()));
        }
    });
    d.list("decal", &out.decals, |d, x| {
        d.word(x.kind as u32);
        d.f(&x.center);
        d.f(&x.right);
        d.f(&x.up);
        d.f(&[x.depth]);
        d.f(&x.color);
        d.f(&[x.opacity]);
        d.word(x.seed);
        d.f(&x.glow);
    });
    let sim = out.vfx(&ribbons).sim;
    d.pods("sim_layer", sim.layers);
    d.pods("sim_look", sim.looks);
    d.pods("sim_row", sim.rows);
    d.pods("height", sim.heights);
    d.list("birth", sim.births, |d, b| {
        d.word(b.0);
        for w in bytemuck::bytes_of(&b.1).chunks_exact(4) {
            d.word(u32::from_le_bytes(w.try_into().unwrap()));
        }
    });
    d.list("clear", sim.clears, |d, c| {
        d.word(c[0]);
        d.word(c[1]);
    });
    d.word(sim.steps);
}

/// Where the moving effect's origin is at `t`, and how fast it goes there.
fn place(t: f32) -> ([f32; 3], [f32; 3]) {
    ([1.0 + 3.0 * t, 0.9 + 0.8 * t - 0.4 * t * t, -2.0 + 0.7 * t * t], [3.0, 0.8 - 0.8 * t, 1.4 * t])
}
fn ground(x: f32, z: f32) -> f32 {
    if z > 7.0 { f32::NEG_INFINITY } else { 0.2 * sin(x * 0.7) * cos(z * 0.5) }
}
/// A body: skin all round a post, its bones' a little further out.
struct Post([f32; 3]);
impl Body for Post {
    fn bone(&self, name: &str) -> Option<u32> {
        (name != "head").then_some(name.len() as u32)
    }
    fn surface(&self, pick: [f32; 3], bones: &[u32]) -> Option<([f32; 3], [f32; 3])> {
        let turn = pick[0] * std::f32::consts::TAU;
        let normal = [cos(turn), 0.0, sin(turn)];
        let r = 0.3 + 0.01 * bones.iter().sum::<u32>() as f32 + 0.1 * pick[2];
        Some(([self.0[0] + normal[0] * r, self.0[1] + 1.7 * pick[1], self.0[2] + normal[2] * r], normal))
    }
}

/// An input's value played: a number a little under the top of its range, a colour of its own.
fn given(effect: &Effect) -> Inputs {
    let mut given = Inputs::NONE;
    for (i, input) in effect.inputs.iter().enumerate() {
        let name: &'static str = Box::leak(input.name.clone().into_boxed_str());
        given = match input.default {
            Value::Number(d) => given.number(name, d * 0.5 + 0.4),
            Value::Color(_) => given.color(name, [0.2 + 0.1 * i as f32, 0.9, 0.5]),
        };
    }
    given
}

fn play(library: &Library, id: EffectId, way: &Way, quality: Quality, d: &mut Digest, until_frame: u32) {
    let effect = library.effect(id);
    let life = integra_vfx::lasts(library, id).min(LONGEST);
    let mut out = Output::default();
    out.compact = way.all;
    out.volumetric = way.all;
    out.draws_fog = way.all;
    out.draws_decals = way.all;
    out.simulated = way.all;
    out.gpu = way.gpu;
    out.reduce_flashing = way.flashing;

    let inputs = if way.moves { given(effect) } else { Inputs::NONE };
    let dumped = d.1.take();
    for k in 0..=((life * 60.0) as u32 + 1).min(until_frame) {
        out.clear();
        let age = k as f32 / 60.0;
        let (at, velocity) = place(age);
        let path = |ago: f32| Some(place(age - ago).0);
        let body = Post(at);
        let mut instance = Instance::at(id, 77 + id.0 as u64, age, [0.5, 1.2, -0.5], [0.6, 0.0, 0.8]);
        if way.moves {
            instance.origin = at;
            instance.velocity = velocity;
            instance.path = Some(&path);
            instance.forward = [0.48, 0.36, 0.8];
            instance.ground = Some(&ground);
            instance.body = Some(&body);
            instance.target = Some([6.0, 2.0, 1.0]);
            instance.wind = [1.5, 0.0, -0.5];
            instance.inputs = inputs.clone();
            instance.rank = 2;
            instance.intensity = 1.2;
        } else if way.until < 1.0 {
            instance.velocity = [0.5, 0.1, 0.25];
            instance.until = life * way.until;
        }
        instance.volumes = way.volumes;
        instance.keep = way.keep;
        instance.scale = way.scale;
        integra_vfx::play(library, &instance, quality, &mut out);
        if k == until_frame {
            d.1 = dumped.clone();
        }
        frame(d, &out);
    }
}

pub fn all(library: &Library) {
    let mut ids: Vec<EffectId> = library.effects().map(|(id, _)| id).collect();
    ids.sort_by_key(|id| id.0);
    for way in &WAYS {
        for &id in &ids {
            let mut line = format!("play_{} {}", way.name, library.effect(id).name);
            for &quality in way.qualities {
                let mut d = Digest::new();
                play(library, id, way, quality, &mut d, u32::MAX);
                line += &format!(" {:016x}", d.0);
            }
            println!("{line}");
        }
    }
}

/// One frame of one effect, a line for each thing handed over.
pub fn dump(library: &Library, args: &[String]) {
    let id = library.id(&args[0]).expect("an effect");
    let way = WAYS.iter().find(|w| w.name == args[1]).expect("a way");
    let quality = Quality::named(&args[2]).unwrap();
    let mut d = Digest(0, Some(Vec::new()));
    play(library, id, way, quality, &mut d, args[3].parse().unwrap());
}

/// A made effect played standing still, and on the move at the highest quality, simulated here and handed to the GPU.
pub fn made(library: &Library, id: EffectId) -> String {
    let hash = |way: &str, quality: Quality| {
        let mut d = Digest::new();
        play(library, id, WAYS.iter().find(|w| w.name == way).unwrap(), quality, &mut d, u32::MAX);
        format!("{:016x}", d.0)
    };
    format!("{} {} {}", hash("still", Quality::High), hash("moving", Quality::Max), hash("handed", Quality::Max))
}
