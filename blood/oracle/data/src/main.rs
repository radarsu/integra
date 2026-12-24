//! Data directories with drawn specs and files, read, packed, installed and damaged; and one client asking for
//! lazy files through a long drawn history: what `data/golden_tests.blood` must reproduce.
//!
//! `cargo run -- DIR` prints the parts of data directory DIR instead: each one's fingerprint, files, bytes and the
//! hash of its blob, and how long reading the index took.
use integra_data::{Catalog, LAZY, MAIN, Need, Pack, Request, Stamp, URL_DIR};
use integra_math::{hash::Fnv64, random::Rng};
use std::path::{Path, PathBuf};

fn print(name: &str, h: Fnv64) { println!("{name:<12} {:016x}", h.finish()); }

fn pick<'a>(r: &mut Rng, of: &[&'a str]) -> &'a str { of[r.below(of.len() as u32) as usize] }

fn text(h: &mut Fnv64, s: &str) {
    h.write(&(s.len() as u64).to_le_bytes());
    h.write(s.as_bytes());
}
fn number(h: &mut Fnv64, n: u64) { h.write(&n.to_le_bytes()); }

fn draw_list(r: &mut Rng, most: u32, of: &[&str]) -> String {
    let list: Vec<String> = (0..r.below(most + 1)).map(|_| format!("\"{}\"", pick(r, of))).collect();
    format!("[{}]", list.join(","))
}

fn draw_rule(r: &mut Rng) -> String {
    let dir = pick(r, &["", "skills", "skills/deep", "skill", "ui", "ui/icons", "Levels", "a.b"]);
    let extensions = draw_list(r, 4, &["json", "svg", "glb", "png", "md", "b/tuning"]);
    let names = ["a.json", "kunai.json", "deep/", "deep/a.json", "icons/", "x.y.json", "tuning.svg", "skills/"];
    let (only, except) = (draw_list(r, 2, &names), draw_list(r, 3, &names));
    let only = if r.below(3) == 0 { format!(",\"only\":{only}") } else { String::new() };
    format!("{{\"dir\":\"{dir}\",\"extensions\":{extensions}{only},\"except\":{except}}}")
}

fn draw_spec(r: &mut Rng) -> String {
    let mut parts = Vec::new();
    for name in ["meshes", LAZY, MAIN, "zoo", "aaa"] {
        if name != MAIN && r.below(3) == 0 { continue; }
        let rules: Vec<String> = (0..1 + r.below(3)).map(|_| draw_rule(r)).collect();
        parts.push(format!("\"{name}\":[{}]", rules.join(",")));
    }
    format!("{{\"parts\":{{{}}}}}", parts.join(","))
}

/// The files of one directory, `pack.json` first; a later one of the same path is the one there.
fn draw_files(r: &mut Rng) -> Vec<(String, Vec<u8>)> {
    let mut files = vec![("pack.json".to_string(), draw_spec(r).into_bytes())];
    for _ in 0..r.below(60) {
        let dir = pick(r, &["", "skills/", "skills/deep/", "skill/", "ui/", "ui/icons/", "Levels/", "a.b/"]);
        let stem = pick(r, &["a", "b", "kunai", "x.y", "tuning", "Zed"]);
        let extension = pick(r, &[".json", ".json", ".svg", ".glb", ".PNG", ".md", ""]);
        let bytes = (0..r.below(300)).map(|_| r.below(256) as u8).collect();
        files.push((format!("{dir}{stem}{extension}"), bytes));
    }
    files
}

fn written(root: &Path, files: &[(String, Vec<u8>)]) {
    let _ = std::fs::remove_dir_all(root);
    for (path, bytes) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

fn listed(h: &mut Fnv64, pack: &Pack) {
    for (path, stamp, part) in pack.entries() {
        text(h, path);
        text(h, part);
        number(h, stamp.size);
        number(h, stamp.hash);
        let url = pack.url(path).unwrap_or_default();
        text(h, &url);
        text(h, url.strip_prefix(URL_DIR).and_then(|u| pack.served(&u[1..])).unwrap_or_default());
    }
    let (files, bytes) = pack.held_now();
    number(h, files as u64);
    number(h, bytes);
    for dir in ["", "skills", "ui/icons", "skill"] {
        for path in pack.paths(dir) { text(h, path); }
        number(h, 0);
        for (path, file) in pack.dir(dir) { text(h, path); h.write(file.bytes); number(h, file.text.is_some() as u64); }
    }
}

/// Bytes cut short, changed in a place, or with another small number over four of them.
fn damage(r: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    match r.below(4) {
        0 => out.truncate(r.below(out.len() as u32) as usize),
        1 | 2 => { let at = r.below(out.len() as u32) as usize; out[at] ^= 1 << r.below(8); }
        _ => {
            let at = 8 + r.below(out.len() as u32 - 11) as usize;
            out[at..at + 4].copy_from_slice(&r.below(100).to_le_bytes());
        }
    }
    out
}

fn refusal(why: &str) -> &str { if why.contains("UTF-8") { "not text" } else { why } }

fn packs(root: &Path) {
    let (mut r, mut h, mut broken) = (Rng::seeded(71), Fnv64::new(), Fnv64::new());
    let mut refused = 0;
    for _ in 0..150 {
        written(root, &draw_files(&mut r));
        let pack = Pack::read(root).unwrap();
        listed(&mut h, &Pack::read(root).unwrap());
        let mut whole: Option<Pack> = None;
        for (part, fingerprint) in pack.parts() {
            text(&mut h, part);
            number(&mut h, fingerprint);
            let blob = pack.encode(part).unwrap();
            h.write(&blob);
            for _ in 0..8 {
                match Pack::decode(damage(&mut r, &blob)) {
                    Ok(pack) => listed(&mut broken, &pack),
                    Err(why) => { refused += 1; text(&mut broken, refusal(&why)); }
                }
            }
            let part = Pack::decode(blob).unwrap();
            match &mut whole { Some(whole) => whole.merge(part).unwrap(), None => whole = Some(part) }
        }
        number(&mut h, pack.encode(LAZY).is_err() as u64);
        listed(&mut h, &whole.unwrap());
    }
    print("packs", h);
    print("broken", broken);
    println!("{refused} refused");
}

const FILES: u64 = 700;

fn lazy(i: u64) -> (String, Vec<u8>) { (format!("levels/n{i}.json"), format!("{{\"n\":{i}}}").into_bytes()) }

fn asking(root: &Path) {
    let mut files: Vec<_> = (0..FILES).map(lazy).collect();
    files.push(("hud.json".into(), b"{}".to_vec()));
    let spec = r#"{"parts":{"lazy":[{"dir":"levels","extensions":["json"]}],"main":[{"dir":"","extensions":["json"]}]}}"#;
    files.push(("pack.json".into(), spec.into()));
    written(root, &files);
    let pack = Pack::read(root).unwrap();
    integra_data::install(vec![pack.encode(MAIN).unwrap()]).unwrap();

    static LEVELS: Catalog<()> = Catalog::new(|| integra_data::get().unwrap(), "levels", |_, _| Ok(()));
    let mut h = Fnv64::new();
    for (id, key) in LEVELS.keys() { number(&mut h, id.0.into()); text(&mut h, key); }
    print("keys", h);

    let (mut r, mut h) = (Rng::seeded(72), Fnv64::new());
    let mut now = 0.0;
    let mut out: Vec<Request> = Vec::new();
    for step in 0..FILES * 24 {
        let near = |r: &mut Rng| (step / 24 + u64::from(r.below(8))).min(FILES);
        let path = |i: u64| if i == FILES { "hud.json".to_string() } else { lazy(i).0 };
        match r.below(12) {
            0..5 => {
                let (i, need) = (near(&mut r), [Need::Now, Need::Soon, Need::Later, Need::Later][r.below(4) as usize]);
                if r.below(3) == 0 { integra_data::request_once(&path(i), need) } else { integra_data::request(&path(i), need) }
            }
            5..7 => {
                now += f64::from(r.below(900));
                for request in integra_data::requests(now) {
                    text(&mut h, request.path);
                    text(&mut h, &request.url);
                    number(&mut h, request.need as u64);
                    out.push(request);
                }
                number(&mut h, 0);
            }
            7 => {
                let i = near(&mut r);
                let bytes = integra_data::take(&path(i));
                number(&mut h, bytes.is_some() as u64);
                h.write(&bytes.unwrap_or_default());
            }
            _ if out.is_empty() => {}
            _ => {
                let request = out.remove(r.below(out.len() as u32) as usize);
                let i: u64 = request.path[8..request.path.len() - 5].parse().unwrap();
                match r.below(4) {
                    _ if request.need == Need::Later => integra_data::warmed(request.path),
                    0 => integra_data::refused(request.path, now),
                    1 => number(&mut h, integra_data::arrive(request.path, b"{}".to_vec()).is_ok() as u64),
                    _ => number(&mut h, integra_data::arrive(request.path, lazy(i).1).is_ok() as u64),
                }
            }
        }
        number(&mut h, integra_data::arrivals());
    }
    for path in integra_data::get().unwrap().held_paths() { text(&mut h, path); }
    number(&mut h, integra_data::get().unwrap().held_now().0 as u64);
    print("asking", h);
    println!("{} arrived", integra_data::arrivals());
}

fn of(root: &Path) {
    let from = std::time::Instant::now();
    let pack = Pack::read(root).unwrap();
    println!("read in {:.0} ms", from.elapsed().as_secs_f64() * 1000.0);
    for (part, fingerprint) in pack.parts() {
        let from = std::time::Instant::now();
        let blob = pack.encode(part).unwrap();
        let packed = from.elapsed();
        let hash = Stamp::of(&blob).hash;
        let from = std::time::Instant::now();
        let (files, bytes) = pack.weight(part);
        let read = Pack::decode(blob).unwrap();
        assert_eq!(read.fingerprint(part), Some(fingerprint));
        println!(
            "{part} {fingerprint:016x} {files} files {bytes} bytes, packed {hash:016x} in {:.0} ms, read in {:.0} ms",
            packed.as_secs_f64() * 1000.0, from.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn main() {
    if let Some(dir) = std::env::args().nth(1) { return of(Path::new(&dir)); }
    let root: PathBuf = std::env::temp_dir().join(format!("oracle-data-{}", std::process::id()));
    packs(&root);
    asking(&root);
    std::fs::remove_dir_all(&root).unwrap();
    of(Path::new("../../../crates/toy/data"));
}
