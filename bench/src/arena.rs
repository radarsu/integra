//! The native arena: integra against Bevy, both Rust, same release profile, one process. Its
//! programs only call [`main`]: `integra-bench` (`src/main.rs`) on the engine's cases, and a
//! game's arena on the engine's and the game's ([`crate::join`]).
//!
//! ```text
//! <program> [--quick] [--case <id or glob>]... [--out <file.json>] [--list]
//! ```
//!
//! Prints each case as it is measured and writes every timing to `--out` (default
//! `target/bench/native.json`), which `js/scoreboard.mjs` judges against `guards.json` together
//! with the web arena's. `scripts/bench.sh` runs both.

use std::path::PathBuf;

use serde_json::json;

use crate::harness::{self, Options, Timing};

/// Read the arguments, measure the cases they pick and write the report.
pub fn main() {
    let mut opts = Options::FULL;
    let mut filters: Vec<String> = Vec::new();
    let mut out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/bench/native.json");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--quick" => opts = Options::QUICK,
            "--case" => filters.push(args.next().expect("--case needs an id or a glob")),
            "--out" => out = PathBuf::from(args.next().expect("--out needs a path")),
            "--list" => {
                for case in crate::cases() {
                    let bevy = crate::bevy::workload(case.id, &case.params).is_some();
                    println!("{:<28} {}{}", case.id, case.title, if bevy { "" } else { "  (no Bevy counterpart)" });
                }
                return;
            }
            other => panic!("unknown argument `{other}`"),
        }
    }

    let cases: Vec<_> =
        crate::cases().into_iter().filter(|c| filters.is_empty() || filters.iter().any(|f| matches(f, c.id))).collect();
    let game = crate::game().map(|g| g.name);
    println!(
        "native arena: integra vs Bevy 0.20.1 — {} cases ({}), {} samples of ≥ {} ms each",
        cases.len(),
        game.map_or("the engine's alone".into(), |g| format!("the engine's and {g}'s")),
        opts.samples,
        opts.sample_ms
    );
    println!("{:<28} {:>12} {:>12} {:>9}", "case", "integra", "bevy", "bevy/int");
    let mut results = Vec::new();
    for case in &cases {
        let mut engines: Vec<(&'static str, Box<dyn crate::Workload>)> =
            vec![("integra", (case.integra)(&case.params))];
        if let Some(bevy) = crate::bevy::workload(case.id, &case.params) {
            engines.push(("bevy", bevy));
        }
        match harness::measure(case, engines, opts) {
            Ok(timings) => {
                print_row(case.id, &timings);
                results.push(json!({ "id": case.id, "title": case.title, "mechanism": case.mechanism, "params": case.params, "timings": timings }));
            }
            Err(e) => {
                println!("{:<28} REFUSED: {e}", case.id);
                results.push(json!({ "id": case.id, "title": case.title, "mechanism": case.mechanism, "params": case.params, "error": e }));
            }
        }
    }
    let report = json!({
        "arena": "native",
        // Whose cases joined the engine's (`crate::join`): the scoreboard holds the run to that game's guards.
        "game": game,
        "engines": { "integra": env!("CARGO_PKG_VERSION"), "bevy": "0.20.1" },
        "options": { "sample_ms": opts.sample_ms, "samples": opts.samples, "warmup_ms": opts.warmup_ms },
        "cases": results,
    });
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).expect("create the report's directory");
    }
    std::fs::write(&out, serde_json::to_string_pretty(&report).unwrap()).expect("write the report");
    println!("wrote {}", out.display());
}

fn print_row(id: &str, timings: &[Timing]) {
    let integra = &timings[0];
    let bevy = timings.iter().find(|t| t.engine == "bevy");
    println!(
        "{:<28} {:>12} {:>12} {:>9}",
        id,
        duration(integra.median_ns),
        bevy.map_or("–".into(), |b| duration(b.median_ns)),
        bevy.map_or("".into(), |b| format!("{:.2}×", b.median_ns / integra.median_ns)),
    );
    for t in timings {
        if let Some(notes) = &t.notes {
            println!("{:<28}   {}: {notes}", "", t.engine);
        }
    }
}

fn duration(ns: f64) -> String {
    match ns {
        ns if ns >= 1e6 => format!("{:.2} ms", ns / 1e6),
        ns if ns >= 1e3 => format!("{:.1} µs", ns / 1e3),
        ns => format!("{ns:.0} ns"),
    }
}

/// `pattern` is an id, or a glob with `*` (`ecs.*`).
fn matches(pattern: &str, id: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == id;
    }
    let mut rest = id;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(r) = rest.strip_prefix(part) else { return false };
            rest = r;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else { return false };
            rest = &rest[at + part.len()..];
        }
    }
    true
}
