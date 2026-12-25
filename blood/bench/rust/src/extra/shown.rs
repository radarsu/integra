//! What a frame of a game spends beside its picture (`../../../shown.blood`): the HUD laid out and drawn, its values
//! handed over, and its sound mixed.

use std::collections::BTreeSet;

use integra_audio::command::{Commands, LOOP, Params, SPATIAL};
use integra_audio::{Mixer, Recipe, synth};
use integra_math::elementary::{sin, sin_cos};
use integra_math::hash::fnv64;
use integra_math::random::Rng;
use integra_ui::{Ui, Value, Values, doc};
use serde::Serialize;
use serde_json::{Value as Json, json};

use super::case;
use crate::{Case, Workload, fixture};

pub fn cases() -> Vec<Case> {
    vec![
        case("shown.hud", "A frame of a game's HUD, everything it binds changing", "Ui::frame", json!({ "still": false }), |_| Box::new(Hud::new(false))),
        case("shown.hud_still", "The same with nothing changing", "Ui::frame", json!({ "still": true }), |_| Box::new(Hud::new(true))),
        case("shown.refill", "Every value of that HUD read from JSON again", "Values::refill", json!({}), |_| Box::new(Refill::new())),
        case("shown.write", "48 slots of a name and seven numbers handed over", "Values::write", json!({}), |_| Box::new(Written::new())),
        case("shown.mixer", "A sixtieth of a second of sound: 48 voices moving in space, reverb, a filter", "Mixer::render", json!({}), |_| Box::new(Mix::new())),
        case("shown.synth", "A second of a four-layer sound made", "synth::render", json!({}), |_| Box::new(Made { recipe: recipe(), seed: 0 })),
    ]
}

const HUD: &str = "ui/hud.json";

/// What a document binds: every name, those that name an icon, and those written in a text.
#[derive(Default)]
struct Binds {
    names: BTreeSet<String>,
    sources: BTreeSet<String>,
    holes: BTreeSet<String>,
}

fn name_of(text: &str) -> Option<&str> {
    let name = text.strip_prefix('!').unwrap_or(text).strip_prefix('$')?;
    Some(name[..name.find(['<', '>', '=', '!']).unwrap_or(name.len())].trim_end())
}

fn binds(json: &Json, key: &str, out: &mut Binds) {
    match json {
        Json::String(s) if key == "text" => {
            let mut rest = s.as_str();
            while let Some(open) = rest.find('{') {
                let hole = &rest[open + 1..open + rest[open..].find('}').unwrap()];
                let name = hole.split(':').next().unwrap().to_owned();
                out.holes.insert(name.clone());
                out.names.insert(name);
                rest = &rest[open + hole.len() + 2..];
            }
        }
        Json::String(s) => {
            if let Some(name) = name_of(s) {
                if key == "src" {
                    out.sources.insert(name.to_owned());
                }
                out.names.insert(name.to_owned());
            }
        }
        Json::Array(items) => items.iter().for_each(|i| binds(i, key, out)),
        Json::Object(map) => map.iter().for_each(|(k, v)| binds(v, k, out)),
        _ => {}
    }
}

/// None empty: to the Rust an empty text is as wide as a space.
const WORDS: [&str; 8] =
    ["Oni", "Ume", "the long way round the mountain", "12:30", "Œuvre — naïve", "7", "a\nb", "Slay the oni of the north gate before dawn"];

/// What the document binds in frame `n`: each name in its own way, changing at its own pace.
fn values(binds: &Binds, icons: &[String], n: u64) -> Values {
    let mut values = Values::new();
    for name in &binds.names {
        let own = fnv64(name.as_bytes());
        let step = n / (1 + own % 7);
        let mut r = Rng::seeded(own ^ (step + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        if r.below(40) == 0 && !binds.holes.contains(name) {
            continue;
        }
        let value = if binds.sources.contains(name) && !icons.is_empty() {
            Value::Text(icons[r.below(icons.len() as u32) as usize].clone())
        } else {
            match own >> 8 & 7 {
                0..=2 => Value::Number(r.unit() as f64),
                3 => Value::Number(r.below(120) as f64),
                4 => Value::Bool(r.below(5) > 0),
                5 => Value::Number(r.range(-3.0, 300.0) as f64),
                6 => Value::Text(WORDS[r.below(8) as usize].to_owned()),
                _ => Value::Number(r.below(4) as f64),
            }
        };
        values.set(name, value);
    }
    values
}

const FRAMES: usize = 64;

/// The HUD's document, and what it binds in each of [`FRAMES`] frames.
fn hud() -> (Ui, Vec<Values>) {
    let files = |path: &str| fixture::read(path);
    let mut found = Binds::default();
    binds(&doc::tree(HUD, &files).unwrap(), "", &mut found);
    let own: Json = serde_json::from_slice(&files(HUD).unwrap()).unwrap();
    let icons: Vec<String> = own["icons"].as_array().map_or(vec![], |all| all.iter().map(|i| i.as_str().unwrap().to_owned()).collect());
    let mut ui = Ui::load(HUD, &files).unwrap();
    ui.set_image("map", 40, 30, &(0..40 * 30 * 4).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>());
    (ui, (0..FRAMES as u64).map(|n| values(&found, &icons, n)).collect())
}

struct Hud {
    ui: Ui,
    values: Vec<Values>,
    still: bool,
    frame: usize,
}

impl Hud {
    fn new(still: bool) -> Hud {
        let (ui, values) = hud();
        let mut hud = Hud { ui, values, still, frame: 0 };
        // Every glyph and icon met before: a frame of a game going on.
        (0..FRAMES).for_each(|_| drop(hud.run()));
        hud
    }
}

impl Workload for Hud {
    fn run(&mut self) -> f64 {
        let values = &self.values[if self.still { 0 } else { self.frame }];
        self.frame = (self.frame + 1) % FRAMES;
        self.ui.frame(1920.0, 1080.0, values, 0.016).quads.len() as f64
    }
}

struct Refill {
    json: [Json; 2],
    held: Values,
    turn: usize,
}

impl Refill {
    fn new() -> Refill {
        let values = hud().1;
        Refill { json: [values[0].tree(), values[1].tree()], held: Values::new(), turn: 0 }
    }
}

impl Workload for Refill {
    /// Two frames' values by turns.
    fn run(&mut self) -> f64 {
        self.turn = 1 - self.turn;
        self.held.refill(&self.json[self.turn]).unwrap();
        self.held.iter().count() as f64
    }
}

#[derive(Serialize)]
struct Slot {
    shown: bool,
    name: String,
    cooldown: f32,
    charges: u32,
    keys: [f32; 4],
}

struct Written {
    slots: Vec<Slot>,
    held: Values,
    turn: u32,
}

impl Written {
    fn new() -> Written {
        let slot = |i: u32| Slot { shown: i % 3 > 0, name: format!("slot {i}"), cooldown: 0.0, charges: i, keys: [0.1, 0.2, 0.3, 0.4] };
        Written { slots: (0..48).map(slot).collect(), held: Values::new(), turn: 0 }
    }
}

impl Workload for Written {
    fn run(&mut self) -> f64 {
        self.turn = (self.turn + 1) % 100;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            slot.cooldown = (self.turn + i as u32) as f32
        }
        self.held.write("slots", &self.slots);
        self.held.iter().count() as f64
    }
}

// ---- Sound ----

const RATE: f32 = 48_000.0;

fn recipe() -> Recipe {
    serde_json::from_str(&fixture::text("sound.json")).unwrap()
}

/// Where voice `i` is at `t`.
fn moving(i: u32, t: f32) -> Params {
    let (s, c) = sin_cos(t * 0.7 + i as f32);
    Params {
        rate: 0.9 + 0.2 * (sin(i as f32 * 0.37 + t) * 0.5 + 0.5),
        gain: [0.05 + 0.05 * c.abs(), 0.05 + 0.05 * s.abs()],
        delay: [0.0003 * (1.0 + c), 0.0003 * (1.0 + s)],
        cutoff: 3_000.0 + 2_000.0 * c,
        highs: [1.0 + 0.8 * c, 1.0 + 0.8 * s],
        send: 0.3,
    }
}

struct Mix {
    mixer: Mixer,
    commands: Commands,
    left: Vec<f32>,
    right: Vec<f32>,
    frame: u32,
}

impl Mix {
    fn new() -> Mix {
        let (recipe, mut mixer, mut c) = (recipe(), Mixer::new(RATE), Commands::default());
        (0..8).for_each(|id| mixer.load(id, synth::render(&recipe, u64::from(id), RATE)));
        c.reverb(1.6, 0.4, 0.3);
        c.world(6_000.0, 1.0);
        for i in 0..48 {
            c.play(i, i % 8, 0, LOOP | SPATIAL, (i * 997 % 48_000) as f32, 0.0, &moving(i, 0.0));
        }
        mixer.apply(&c.words);
        Mix { mixer, commands: c, left: vec![0.0; 800], right: vec![0.0; 800], frame: 0 }
    }
}

impl Workload for Mix {
    fn run(&mut self) -> f64 {
        self.commands.clear();
        (0..48).for_each(|i| self.commands.set(i, &moving(i, self.frame as f32 / 60.0)));
        self.mixer.apply(&self.commands.words);
        self.mixer.render(&mut self.left, &mut self.right);
        self.frame += 1;
        // How loud it is: the port takes its exponentials from `ig.math`, so the last bits differ.
        self.left.iter().zip(&self.right).fold(0.0, |sum, (l, r)| sum + f64::from(l.abs()) + f64::from(r.abs())).round()
    }
}

struct Made {
    recipe: Recipe,
    seed: u64,
}

impl Workload for Made {
    fn run(&mut self) -> f64 {
        self.seed = self.seed % 8 + 1;
        let pcm = synth::render(&self.recipe, self.seed, RATE);
        pcm.frames() as f64
    }
}
