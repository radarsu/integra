//! The made effects (`made/`): what the Rust engine's own tests are written on. Each as it stands and with each of
//! `variants.txt`'s changes: what is said of it if it does not read, else what it is, what lint finds, what it costs and
//! what it plays. Of `options.txt`, small effects written for the options neither they nor the game's files use. And of
//! `sources.txt`, what is said of a broken texture, table of ramps, piece and effect file.
use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};

use integra_vfx::{EffectId, Library, Quality, Sources};
use serde_json::Value;

use crate::{cost, lint, play, text_hash};

const MADE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/made/");

fn folder(name: &str) -> Vec<(String, String)> {
    let mut files: Vec<_> = fs::read_dir(format!("{MADE}{name}"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .map(|p| (p.file_stem().unwrap().to_str().unwrap().to_string(), fs::read_to_string(&p).unwrap()))
        .collect();
    files.sort();
    files
}
fn lent(files: &[(String, String)]) -> Vec<(&str, &[u8])> {
    files.iter().map(|(n, b)| (n.as_str(), b.as_bytes())).collect()
}

/// The made textures, ramps and pieces, with no effect.
fn library() -> Library {
    let (textures, debris) = (folder("textures"), folder("debris"));
    let ramps = fs::read(format!("{MADE}ramps.json")).unwrap();
    Library::parse(&Sources { textures: lent(&textures), ramps: &ramps, effects: vec![], debris: lent(&debris) }).unwrap()
}

/// Each line of `from` (`options.txt` unless another is named) read as an effect beside the made ones.
pub fn options(from: Option<&String>) {
    let written = fs::read_to_string(from.map_or(concat!(env!("CARGO_MANIFEST_DIR"), "/options.txt"), String::as_str)).unwrap();
    let effects = folder("effects");
    let mut library = library();
    let mut files: BTreeMap<&str, Value> = effects.iter().map(|(n, t)| (n.as_str(), serde_json::from_str(t).unwrap())).collect();
    for (k, line) in written.lines().enumerate() {
        files.insert("it", serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}")));
        let told = catch_unwind(AssertUnwindSafe(|| one("options", &mut library, "it", &(k + 1).to_string(), &files)));
        if told.is_err() {
            println!("options {} panics", k + 1);
            library = self::library();
        }
    }
}

/// Each line of `sources.txt` (`<texture, ramps, debris or effect> <place> <the file>`) read with the made ones. What a
/// value is refused for ends in its line and column here, where the port begins with its place (`-`: at none, the words
/// name it).
pub fn sources() {
    let (textures, debris) = (folder("textures"), folder("debris"));
    let ramps = fs::read_to_string(format!("{MADE}ramps.json")).unwrap();
    for line in fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/sources.txt")).unwrap().lines() {
        let mut parts = line.splitn(3, ' ');
        let (kind, place, text) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
        let mut sources =
            Sources { textures: lent(&textures), ramps: ramps.as_bytes(), effects: vec![], debris: lent(&debris) };
        match kind {
            "texture" => sources.textures.push(("it", text.as_bytes())),
            "ramps" => sources.ramps = text.as_bytes(),
            "debris" => sources.debris.push(("it", text.as_bytes())),
            "effect" => sources.effects.push(("it", text.as_bytes())),
            _ => panic!("{line}"),
        }
        let (_, wrong) = Library::parse_all(&sources);
        let mut said = wrong.join(" | ");
        if serde_json::from_str::<Value>(text).is_ok() && let Some(at) = said.rfind(" at line ") {
            said.truncate(at);
            if place != "-" {
                let named = if kind == "ramps" { "vfx ramps: ".to_string() } else { format!("vfx {kind} `it`: ") };
                said = said.replacen(&named, &format!("{named}`{place}`: "), 1);
            }
        }
        println!("sources {}", if said.is_empty() { "nothing wrong" } else { &said });
    }
}

/// What one frame of the effect in the file `args[0]` hands over ([`play::dump`]), or what it costs (`args[1]` is `cost`).
pub fn dump(args: &[String]) {
    let mut library = library();
    let mut files: BTreeMap<&str, Value> = BTreeMap::new();
    let effects = folder("effects");
    files.extend(effects.iter().map(|(n, t)| (n.as_str(), serde_json::from_str(t).unwrap())));
    files.insert("it", serde_json::from_str(&fs::read_to_string(&args[0]).unwrap()).unwrap());
    let id = library.add("it", &files).unwrap();
    if args[1] == "cost" {
        return Quality::ALL.iter().for_each(|&q| println!("{}", cost::row(&library, id, q)));
    }
    play::dump(&library, &[&["it".to_string()], &args[1..]].concat());
}

pub fn all() {
    let effects = folder("effects");
    let mut library = library();
    let files: BTreeMap<&str, Value> = effects.iter().map(|(n, t)| (n.as_str(), serde_json::from_str(t).unwrap())).collect();
    let variants = fs::read_to_string(format!("{MADE}variants.txt")).unwrap();
    for (name, _) in &effects {
        one("made", &mut library, name, name, &files);
    }
    for (k, line) in variants.lines().enumerate() {
        let mut parts = line.split(" | ");
        let name = parts.next().unwrap();
        let mut text = effects.iter().find(|e| e.0 == name).unwrap().1.clone();
        for change in parts {
            let (from, to) = change.split_once(" => ").or(change.split_once(" =>")).unwrap();
            assert!(text.contains(from), "{name} has no `{from}`");
            text = text.replace(from, to);
        }
        let mut files = files.clone();
        files.insert(name, serde_json::from_str(&text).unwrap_or_else(|e| panic!("{line}: {e}")));
        one("made", &mut library, name, &format!("{name}#{}", k + 1), &files);
    }
}

fn one(kind: &str, library: &mut Library, name: &str, called: &str, files: &BTreeMap<&str, Value>) {
    let id: EffectId = match library.add(name, files) {
        Ok(id) => id,
        Err(why) => return println!("{kind} {called} {why}"),
    };
    let flat = text_hash(&library.effect(id).flat.to_string());
    let costs: Vec<String> = Quality::ALL.iter().map(|&q| text_hash(&cost::row(library, id, q))).collect();
    println!("{kind} {called} {flat} {} {}", costs.join(" "), play::made(library, id));
    lint::say(kind, library, id);
    library.remove(id);
}
