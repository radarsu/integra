//! A document's frames on screens of several sizes, everything it binds changing: what is reported and drawn.
use std::collections::BTreeSet;
use integra_math::hash::fnv64;
use integra_math::random::Rng;
use integra_ui::{Ui, Value, Values, attention::Moment};
use serde_json::Value as Json;
use crate::H;

pub fn files(path: &str) -> Option<Vec<u8>> { std::fs::read(path).ok() }

/// What a document binds: every name, those that name an icon, and those written in a text.
#[derive(Default)]
struct Binds { names: BTreeSet<String>, sources: BTreeSet<String>, holes: BTreeSet<String> }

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
        Json::String(s) => if let Some(name) = name_of(s) {
            if key == "src" { out.sources.insert(name.to_owned()); }
            out.names.insert(name.to_owned());
        },
        Json::Array(items) => items.iter().for_each(|i| binds(i, key, out)),
        Json::Object(map) => map.iter().for_each(|(k, v)| binds(v, k, out)),
        _ => {}
    }
}

/// None empty: to the Rust an empty text is as wide as a space.
pub const WORDS: [&str; 8] = ["Oni", "Ume", "the long way round the mountain", "12:30", "Œuvre — naïve", "7", "a\nb", "Slay the oni of the north gate before dawn"];

/// What the document binds in frame `n`: each name in its own way, changing at its own pace.
fn values(binds: &Binds, icons: &[String], n: usize) -> Values {
    let mut values = Values::new();
    for name in &binds.names {
        let own = fnv64(name.as_bytes());
        let step = n as u64 / (1 + own % 7);
        let mut r = Rng::seeded(own ^ (step + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        if r.below(40) == 0 && !binds.holes.contains(name) { continue }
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

pub const SCREENS: [(f32, f32); 4] = [(1920.0, 1080.0), (1280.0, 720.0), (2560.0, 1440.0), (1000.0, 900.0)];

pub struct Run { ui: Ui, binds: Binds, icons: Vec<String>, stay: usize }

/// `stay`: frames on one screen before the next.
pub fn load(path: &str, stay: usize) -> Run {
    let tree = integra_ui::doc::tree(path, &files).unwrap();
    let mut b = Binds::default();
    binds(&tree, "", &mut b);
    b.names.retain(|name| !name.starts_with("attention."));
    let doc: Json = serde_json::from_slice(&files(path).unwrap()).unwrap();
    let icons = doc["icons"].as_array().map_or(vec![], |a| a.iter().map(|i| i.as_str().unwrap().to_owned()).collect());
    let mut ui = Ui::load(path, &files).unwrap();
    ui.set_image("map", 40, 30, &(0..40 * 30 * 4).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>());
    Run { ui, binds: b, icons, stay }
}

impl Run {
    pub fn values(&self, n: usize) -> Values { values(&self.binds, &self.icons, n) }
    pub fn play(&mut self, n: usize, values: &Values) -> usize {
        self.ui.frame(1920.0, 1080.0, values, if n % 5 == 4 { 0.11 } else { 0.016 }).quads.len()
    }
}

pub fn case(run: &mut Run, n: usize) -> u64 {
    let (width, height) = SCREENS[n / run.stay % 4];
    let mut values = run.values(n);
    let dt = if n % 5 == 4 { 0.11 } else { 0.016 };
    attend(&mut run.ui, n, dt, &mut values);
    seen(&mut run.ui, width, height, &values, dt)
}

/// How the moment stands in frame `n`: as tense, as bright, about as much and with as much to keep clear as it falls out.
pub fn attend(ui: &mut Ui, n: usize, dt: f32, values: &mut Values) {
    let mut r = Rng::seeded(fnv64(b"moment") ^ (n as u64 / 3 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let (tension, light) = (r.below(4) as f32 / 3.0, r.unit());
    let about = ["", "parry", "Ume parry"][r.below(3) as usize];
    let clear: Vec<[f32; 4]> = (0..r.below(4)).map(|_| {
        let (left, top) = (r.range(-0.1, 0.9), r.range(-0.1, 0.9));
        let right = left + r.range(0.0, 0.5);
        [left, top, right, top + r.range(0.0, 0.5)]
    }).collect();
    ui.attend(&Moment { tension, light, about, clear: &clear }, dt, values);
}

/// A frame to the bit: every node and quad, what is said and heard, and what the atlas did.
pub fn seen(ui: &mut Ui, width: f32, height: f32, values: &Values, dt: f32) -> u64 {
    let mut h = H::new();
    for q in ui.frame(width, height, values, dt).quads {
        for part in [q.rect, q.color, q.color_bottom, q.border_color, q.uv, q.shape, q.mode] {
            for x in part { h.f(x) }
        }
    }
    let report = ui.report();
    for n in &report.nodes {
        h.n(fnv64(n.id.as_bytes()));
        for x in n.rect.into_iter().chain([n.opacity]) { h.f(x) }
    }
    for w in &report.warnings { h.n(fnv64(w.as_bytes())) }
    for s in &report.sounds { h.n(fnv64(s.event.as_bytes())); h.f(s.volume); h.n(fnv64(s.node.as_bytes())) }
    h.n(report.atlas.rasterized as u64);
    h.n(report.atlas.evicted as u64);
    h.0.finish()
}
