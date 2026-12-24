//! What is read of the game's files, and what is said of broken ones.
use std::collections::BTreeMap;
use std::fs;

use integra_vfx::{Library, Sources};
use serde_json::Value;

use crate::text_hash;

pub const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../shinobi-society/data/vfx/");

pub struct Files {
    pub textures: Vec<(String, Vec<u8>)>,
    pub ramps: Vec<u8>,
    pub effects: Vec<(String, Vec<u8>)>,
    pub debris: Vec<(String, Vec<u8>)>,
}

fn folder(name: &str) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(format!("{DATA}{name}"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| (p.file_stem().unwrap().to_str().unwrap().to_string(), fs::read(&p).unwrap()))
        .collect();
    files.sort();
    files
}

fn lent(files: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
    files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect()
}

impl Files {
    pub fn read() -> Files {
        Files {
            textures: folder("textures"),
            ramps: fs::read(format!("{DATA}ramps.json")).unwrap(),
            effects: folder("effects"),
            debris: folder("debris"),
        }
    }
    pub fn library(&self) -> Library {
        let sources =
            Sources { textures: lent(&self.textures), ramps: &self.ramps, effects: lent(&self.effects), debris: lent(&self.debris) };
        Library::parse(&sources).unwrap()
    }
}

/// The docs' names as the port writes them, on one line each.
fn as_ported(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for (key, v) in o.iter_mut() {
                match v {
                    Value::String(s) if key == "description" => *s = ported_text(s),
                    v => as_ported(v),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(as_ported),
        _ => {}
    }
}
/// Only what a doc says: its words, less every mark of how each language writes a name.
pub fn ported_text(text: &str) -> String {
    let text = text.replace("::", ".").replace("integra_render.", "ig.render.").replace("crate.body", "ig.vfx.Surroundings");
    let text = text.replace("crate.sim", "ig.vfx.Sim").replace("crate.", "ig.vfx.");
    text.replace(['[', ']', '`'], "").split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn schema() {
    let mut schema = integra_vfx::schema();
    as_ported(&mut schema);
    let Value::Object(top) = &schema else { return };
    for (key, v) in top {
        if key == "$defs" {
            for (name, v) in v.as_object().unwrap() {
                println!("schema {name} {}", text_hash(&v.to_string()));
            }
        } else {
            println!("schema {key} {}", text_hash(&v.to_string()));
        }
    }
}

pub fn read(library: &Library) {
    for (_, e) in library.effects() {
        let inputs: Vec<String> = e.inputs.iter().map(|i| format!("{} {} {}", i.name, i.about, i.to_json())).collect();
        let params: Vec<String> = e.params.iter().map(|p| format!("{} {} {} {}", p.name, p.about, p.default, p.used)).collect();
        let beats: Vec<String> = e
            .beats
            .iter()
            .map(|b| format!("{} {:?} {:?} {} {} {}", b.name, b.lead, b.over, b.start, b.end, b.by.name()))
            .collect();
        let low: Vec<String> = e.low.iter().map(|s| format!("{} {:?}", s.name, s.layers)).collect();
        println!(
            "read {} {} {} {} {} {}",
            e.name,
            e.layers.len(),
            text_hash(&e.flat.to_string()),
            text_hash(&format!("{}|{}|{}", params.join("\n"), e.uses.join(" "), inputs.join("\n"))),
            text_hash(&format!("{}|{}|{}|{:?}", e.about, beats.join("\n"), low.join("\n"), e.reference)),
            format!("{} {} {} {} {}", e.duration, e.size, e.trails(), e.on_body(), e.simulates()),
        );
    }
}

pub fn broken(files: &Files) {
    let written = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/broken.txt")).unwrap();
    let mut all: BTreeMap<&str, Value> =
        files.effects.iter().map(|(n, b)| (n.as_str(), serde_json::from_slice(b).unwrap())).collect();
    for line in written.lines() {
        all.insert("it", serde_json::from_str(line).unwrap());
        let mut library = files.library_without_effects();
        println!("broken {}", library.add("it", &all).err().unwrap_or("nothing wrong".into()));
    }
}

impl Files {
    fn library_without_effects(&self) -> Library {
        let sources = Sources { textures: lent(&self.textures), ramps: &self.ramps, effects: vec![], debris: lent(&self.debris) };
        Library::parse(&sources).unwrap()
    }
}

/// The schema whole, to look at where the two differ.
pub fn schema_text() {
    let mut schema = integra_vfx::schema();
    as_ported(&mut schema);
    println!("{schema}");
}
