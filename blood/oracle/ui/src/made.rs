//! Documents made at random of the parts in `ui/fixtures/parts.json`, played a few frames: as `ui/made_tests.blood`
//! makes and plays them.
use std::collections::HashMap;
use integra_math::hash::fnv64;
use integra_math::random::Rng;
use integra_ui::{Ui, Value, Values};
use serde_json::Value as Json;
use crate::{H, document};

/// A node's fields and its style's as JSON, each set once: the last said counts.
#[derive(Default)]
struct Fields { of: Vec<(String, String)>, style: Vec<(String, String)> }

fn set(fields: &mut Vec<(String, String)>, key: &str, text: String) {
    fields.retain(|f| f.0 != key);
    fields.push((key.to_owned(), text));
}
fn object(fields: &[(String, String)]) -> String {
    let said: Vec<String> = fields.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect();
    format!("{{{}}}", said.join(", "))
}
impl Fields {
    fn add(&mut self, part: &Json) {
        for (key, value) in part.as_object().unwrap() {
            if key != "style" { set(&mut self.of, key, value.to_string()); continue }
            for (key, value) in value.as_object().unwrap() { set(&mut self.style, key, value.to_string()) }
        }
    }
    fn drop(&mut self, keys: &[&str]) { self.of.retain(|f| !keys.contains(&f.0.as_str())) }
    fn text(mut self) -> String {
        let style = object(&self.style);
        set(&mut self.of, "style", style);
        object(&self.of)
    }
}

pub struct Maker { parts: Json, r: Rng, nodes: usize, mapped: bool }

impl Maker {
    pub fn new(parts: &str, n: usize) -> Maker {
        Maker { parts: serde_json::from_str(parts).unwrap(), r: Rng::seeded(n as u64), nodes: 0, mapped: false }
    }
    fn add(&mut self, node: &mut Fields, group: &str) {
        for entry in self.parts[group].as_array().unwrap() {
            let entry = entry.as_array().unwrap();
            if self.r.below(entry[0].as_u64().unwrap() as u32) > 0 { continue }
            node.add(&entry[1 + self.r.below(entry.len() as u32 - 1) as usize]);
        }
    }
    pub fn document(&mut self) -> String {
        let mut head = Fields::default();
        self.add(&mut head, "head");
        head.add(&serde_json::json!({"fonts": [{"name": "text", "src": "text.ttf"}, {"name": "strong", "src": "strong.ttf"}]}));
        let root = self.node(0, "", None);
        set(&mut head.of, "root", root);
        object(&head.of)
    }
    /// A node at `depth`, `each` ending its id (it is one of a repeat's copies), of the map's `role` if it has one.
    fn node(&mut self, depth: u32, each: &str, role: Option<&str>) -> String {
        const KINDS: [&str; 9] = ["box", "box", "box", "text", "text", "bar", "ring", "icon", "image"];
        let kind = if depth == 0 { "box" } else { KINDS[self.r.below(9) as usize] };
        let mut node = Fields::default();
        set(&mut node.of, "kind", format!("\"{kind}\""));
        if self.r.below(6) == 0 { set(&mut node.of, "use", format!("\"t-{kind}\"")) }
        self.add(&mut node, "any");
        self.add(&mut node, kind);
        if depth == 0 { node.style = vec![("width".into(), "\"100%\"".into()), ("height".into(), "\"100%\"".into())] }
        if let Some(role) = role {
            self.add(&mut node, role);
            if role == "label" { node.drop(&["at", "translate"]) }
        }
        let mut each = each.to_owned();
        if depth > 0 && role.is_none() && each.is_empty() && self.r.below(8) == 0 {
            each = "-@{k}".to_owned();
            let times = 1 + self.r.below(4);
            let counted = self.r.below(2) == 0;
            if counted { node.drop(&["present"]) }
            let count = if counted { ", \"count\": \"$c0\"" } else { "" };
            set(&mut node.of, "repeat", format!("{{\"times\": {times}, \"as\": \"k\"{count}}}"));
        }
        self.nodes += 1;
        if self.r.below(8) > 0 {
            let id = if self.r.below(12) == 0 { "shared".to_owned() } else { format!("n{}", self.nodes) };
            set(&mut node.of, "id", format!("\"{id}{each}\""));
        }
        let mut children = vec![];
        if depth < 4 && (kind == "box" || self.r.below(6) == 0) {
            for _ in 0..1 + self.r.below(4) { children.push(self.node(depth + 1, &each, None)) }
            if depth > 0 && each.is_empty() && role.is_none() && !self.mapped && self.r.below(2) == 0 {
                self.mapped = true;
                for role in ["mark", "label", "mark", "label", "label"] {
                    children.push(self.node(4, &each, Some(role)));
                }
            }
        }
        set(&mut node.of, "children", format!("[{}]", children.join(", ")));
        node.text()
    }
}

const ICONS: [&str; 4] = ["seal.svg", "paper.svg", "dot.svg", "nowhere.svg"];

/// What frame `n` of document `of` hands over: units, truths, numbers, counts, words and icons, each at its own pace.
fn values(of: usize, n: usize) -> Values {
    let mut values = Values::new();
    for (kind, count) in [("u", 5), ("b", 5), ("n", 5), ("c", 3), ("w", 3), ("s", 2)] {
        for i in 0..count {
            let name = format!("{kind}{i}");
            let own = fnv64(name.as_bytes());
            let step = n as u64 / (1 + own % 5) + (of as u64) * 100;
            let mut r = Rng::seeded(own ^ (step + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            if r.below(40) == 0 && kind != "w" { continue }
            values.set(name, match kind {
                "u" => Value::Number(r.unit() as f64),
                "b" => Value::Bool(r.below(3) > 0),
                "n" => Value::Number(r.range(-3.0, 300.0) as f64),
                "c" => Value::Number(r.below(5) as f64),
                "w" => Value::Text(document::WORDS[r.below(8) as usize].to_owned()),
                _ => Value::Text(ICONS[r.below(4) as usize].to_owned()),
            });
        }
    }
    values
}

fn picture(of: usize) -> (u32, u32, Vec<u8>) {
    let (w, h) = if of < 2 { (40, 30) } else { (24, 50) };
    let mut rgba: Vec<u8> = (0..(w * h * 4) as usize).map(|i| (i * 7 % 251) as u8).collect();
    if of == 1 { for i in 1000..1100 { rgba[i] = 9 } }
    (w, h, rgba)
}

pub const FRAMES: usize = 10;
const STEPS: [f32; 5] = [0.016, 0.016, 0.05, 0.0, 0.11];

/// Everything document `n` draws and reports, frame by frame; or that it is refused.
pub fn frames(n: usize, files: &HashMap<&str, Vec<u8>>) -> Result<Vec<u64>, String> {
    let doc = Maker::new(std::str::from_utf8(&files["parts.json"]).unwrap(), n).document();
    let mut ui = Ui::load("doc.json", &|path: &str| {
        if path == "doc.json" { Some(doc.clone().into_bytes()) } else { files.get(path).cloned() }
    }).map_err(|refused| refused.to_string())?;
    Ok((0..FRAMES).map(|frame| {
        if frame % 4 == 0 {
            let (w, h, rgba) = picture(frame / 4);
            ui.set_image("map", w, h, &rgba);
        }
        let (w, h) = document::SCREENS[(n + frame / 4) % 4];
        let mut values = values(n, frame);
        document::attend(&mut ui, n * 100 + frame, STEPS[frame % 5], &mut values);
        document::seen(&mut ui, w, h, &values, STEPS[frame % 5])
    }).collect())
}

pub fn files() -> HashMap<&'static str, Vec<u8>> {
    let mut files = HashMap::new();
    for name in ["parts.json", "seal.svg", "paper.svg", "dot.svg"] {
        files.insert(name, std::fs::read(format!("ui/fixtures/{name}")).unwrap());
    }
    for (name, file) in [("text.ttf", "Medium"), ("strong.ttf", "Bold")] {
        files.insert(name, std::fs::read(format!("../../shinobi-society/data/ui/fonts/SasameSerif-{file}.ttf")).unwrap());
    }
    files
}

/// All its frames; nothing for one that is refused or that the engine panics over.
pub fn case(n: usize) -> u64 {
    thread_local!(static FILES: HashMap<&'static str, Vec<u8>> = files());
    let drawn = FILES.with(|files| std::panic::catch_unwind(|| frames(n, files).unwrap_or_default()));
    let mut h = H::new();
    match drawn {
        Ok(frames) => frames.into_iter().for_each(|frame| h.n(frame)),
        Err(_) => eprintln!("the engine panics over document {n}"),
    }
    h.0.finish()
}

/// Says document `n`, and what each frame of it comes to.
pub fn show(n: usize) {
    let files = files();
    println!("{}", Maker::new(std::str::from_utf8(&files["parts.json"]).unwrap(), n).document());
    println!("{n} {:?}", frames(n, &files).unwrap_or_default());
}
