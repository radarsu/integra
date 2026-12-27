//! The case files beside this crate, which the Rust and `ig.model`'s tests both read: small recipes and glTFs,
//! one per option, limit and refusal. `cases` writes what the Rust makes of each to `<list>-said.txt`.
//!
//! A case file is text: `== <case>`, then its files, each `-- <path>` and its lines. Files before the first case
//! are in every case, and `made.json` (or `made.glb`) is the one loaded. A `.png` is written as `width height r g b
//! a` (one colour, or more after it, texel by texel over and over); a `.glb` as its JSON, then a line `bin` of runs
//! (`f32 0 1 | u16 0 1 2 | png 4 4 255 0 0 255`), each run on a boundary of four bytes and a buffer view of its own
//! where the JSON says `VIEWS`.
use std::collections::BTreeMap;

use integra_math::hash::Fnv64;
use integra_model::asset;

type Set = BTreeMap<String, Vec<u8>>;

fn picture(numbers: &str) -> Vec<u8> {
    let n: Vec<u32> = numbers.split_whitespace().map(|x| x.parse().expect(numbers)).collect();
    let texels = n[2..].iter().map(|&x| x as u8).cycle().take((n[0] * n[1] * 4) as usize);
    super::codecs::encode_png(n[0], n[1], png::ColorType::Rgba, &texels.collect::<Vec<u8>>())
}

/// A `.glb` as a case file writes it.
fn glb(text: &str) -> Vec<u8> {
    let (json, runs) = text.split_once("\nbin ").unwrap_or((text, ""));
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    for run in runs.split('|').map(str::trim).filter(|r| !r.is_empty()) {
        let (kind, list) = run.split_once(' ').expect(run);
        let from = bin.len();
        if kind == "png" {
            bin.extend(picture(list));
        } else {
            for x in list.split_whitespace() {
                let x: f64 = x.parse().expect(x);
                match kind {
                    "f32" => bin.extend((x as f32).to_le_bytes()),
                    "u32" => bin.extend((x as u32).to_le_bytes()),
                    "u16" => bin.extend((x as u16).to_le_bytes()),
                    "i16" => bin.extend((x as i16).to_le_bytes()),
                    "u8" => bin.push(x as u8),
                    "i8" => bin.extend((x as i8).to_le_bytes()),
                    _ => panic!("{kind}"),
                }
            }
        }
        views.push(format!(r#"{{"buffer": 0, "byteOffset": {from}, "byteLength": {}}}"#, bin.len() - from));
        bin.resize(bin.len().next_multiple_of(4), 0);
    }
    let mut json = json.replace("VIEWS", &format!("[{}]", views.join(", "))).into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(chunk);
    }
    out
}

/// Every case of `text`: its name and its files.
fn cases(text: &str) -> Vec<(String, Set)> {
    let files = |text: &str| -> Set {
        text.split("\n-- ")
            .skip(1)
            .map(|file| {
                let (path, body) = file.split_once('\n').unwrap_or((file, ""));
                let body = body.trim_end();
                let bytes = match path.rsplit('.').next() {
                    Some("glb") => glb(body),
                    Some("png") => picture(body),
                    _ => body.as_bytes().to_vec(),
                };
                (path.to_string(), bytes)
            })
            .collect()
    };
    let mut parts = text.split("\n== ");
    let shared = files(parts.next().unwrap());
    parts
        .map(|case| {
            let mut set = shared.clone();
            set.extend(files(case));
            (case.lines().next().unwrap().to_string(), set)
        })
        .collect()
}

struct Files<'a>(&'a Set);
impl integra_model::Files for Files<'_> {
    fn read(&self, path: &str) -> Option<String> {
        self.0.get(path).map(|b| String::from_utf8(b.clone()).unwrap())
    }
    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.0.get(path).cloned()
    }
}

/// A recipe's asset and all its report says, as one hash; and its source hash.
fn recipe(set: &Set) -> Result<String, String> {
    let files = Files(set);
    let hashing = asset::Hashing::new(&files);
    integra_model::load("made.json", &hashing).map_err(|e| e.to_string())?;
    let baked = integra_model::bake_file("made.json", &files)?;
    let mut h = Fnv64::new();
    h.write(&asset::write(&baked, 0, None)?);
    let r = &baked.report;
    let counts = [r.vertices, r.triangles, r.grid[0], r.grid[1], r.grid[2], r.culled, r.part_vertices, r.charts, r.texels, r.seams, r.hair_cards, r.hair_strands, r.cloth_particles, r.cloth_pins];
    counts.iter().for_each(|&n| h.write_u64(n as u64));
    for (name, n) in r.coverage.iter().chain(&r.decal_coverage) {
        h.write(name.as_bytes());
        h.write_u64(*n as u64);
    }
    let warnings: Vec<String> = r.warnings.iter().map(|w| format!(" | {w}")).collect();
    Ok(format!("{:016x} {:016x}{}", h.finish(), hashing.hash(), warnings.concat()))
}

fn mesh(set: &Set) -> Result<String, String> {
    let mut h = Fnv64::new();
    super::bakes::parsed(&mut h, &integra_model::parse_glb(&set["made.glb"])?);
    Ok(format!("{:016x}", h.finish()))
}

pub fn write(list: &str) {
    let text = std::fs::read_to_string(format!("{list}.txt")).expect(list);
    let mut said = String::new();
    std::panic::set_hook(Box::new(|_| ()));
    for (name, set) in cases(&text) {
        let made = std::panic::catch_unwind(|| if set.contains_key("made.glb") { mesh(&set) } else { recipe(&set) });
        let line = match made {
            Ok(Ok(made)) => made,
            Ok(Err(why)) => format!("refused: {}", why.replace('\n', " ")),
            Err(_) => "panicked".into(),
        };
        said += &format!("{name} => {line}\n");
    }
    std::fs::write(format!("{list}-said.txt"), said).unwrap();
}
