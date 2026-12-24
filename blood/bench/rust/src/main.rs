//! The native host: times the Rust engine, linked in, against the Blood port, a shared library, on every
//! case. `../run.mjs` is its twin for WebAssembly.
//!
//! ```text
//! blood-bench --blood <libig_bench.so> --integra <dir> --out <json> [--case <id or glob>]... [--quick] [--list]
//! ```

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::time::Instant;

use blood_bench::*;
use serde_json::{Value, json};

unsafe extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

/// One side: the functions both export.
struct Side {
    files: u64,
    give: unsafe extern "C" fn(u64, *const u8, usize, *const u8, usize),
    open: unsafe extern "C" fn(u64, *const u8, usize, *const u8, usize) -> u64,
    prepare: unsafe extern "C" fn(u64, u32),
    run: unsafe extern "C" fn(u64, u32) -> f64,
    state: unsafe extern "C" fn(u64) -> u64,
    close: unsafe extern "C" fn(u64),
}

impl Side {
    fn rust() -> Side {
        Side {
            files: bench_files(),
            give: bench_give,
            open: bench_open,
            prepare: bench_prepare,
            run: bench_run,
            state: bench_state,
            close: bench_close,
        }
    }

    fn blood(library: &str) -> Side {
        let path = CString::new(library).unwrap();
        // RTLD_NOW | RTLD_LOCAL
        let handle = unsafe { dlopen(path.as_ptr(), 2) };
        assert!(!handle.is_null(), "{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
        let symbol = |name: &CStr| {
            let at = unsafe { dlsym(handle, name.as_ptr()) };
            assert!(!at.is_null(), "{library} has no {name:?}");
            at
        };
        unsafe {
            let files: extern "C" fn() -> u64 = std::mem::transmute(symbol(c"bench_files"));
            Side {
                files: files(),
                give: std::mem::transmute(symbol(c"bench_give")),
                open: std::mem::transmute(symbol(c"bench_open")),
                prepare: std::mem::transmute(symbol(c"bench_prepare")),
                run: std::mem::transmute(symbol(c"bench_run")),
                state: std::mem::transmute(symbol(c"bench_state")),
                close: std::mem::transmute(symbol(c"bench_close")),
            }
        }
    }
}

struct Options {
    /// Each sample runs for about this long.
    sample_ms: f64,
    samples: usize,
    /// Of a slow case fewer: not past this long, once it has `fewest`.
    most_ms: f64,
    fewest: usize,
    warmup_ms: f64,
}

const FULL: Options = Options { sample_ms: 10.0, samples: 31, most_ms: 2500.0, fewest: 9, warmup_ms: 100.0 };
const QUICK: Options = Options { sample_ms: 3.0, samples: 7, most_ms: 400.0, fewest: 3, warmup_ms: 10.0 };

/// The first runs of both must check alike, to the bit: this many.
const CHECKED: usize = 3;

fn main() {
    let (mut blood, mut integra, mut out, mut wanted, mut options, mut list) = (None, None, None, Vec::new(), FULL, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--blood" => blood = Some(value()),
            "--integra" => integra = Some(PathBuf::from(value())),
            "--out" => out = Some(value()),
            "--case" => wanted.push(value()),
            "--quick" => options = QUICK,
            "--list" => list = true,
            _ => panic!("unknown argument {arg}"),
        }
    }
    let cases: Vec<Case> =
        all().into_iter().filter(|c| wanted.is_empty() || wanted.iter().any(|w| matches(w, c.id))).collect();
    if list {
        cases.iter().for_each(|c| println!("{}", c.id));
        return;
    }
    let sides = [Side::rust(), Side::blood(&blood.expect("--blood"))];
    let integra = integra.expect("--integra");
    for (name, bytes) in files(&integra) {
        for side in &sides {
            unsafe { (side.give)(side.files, name.as_ptr(), name.len(), bytes.as_ptr(), bytes.len()) };
        }
    }
    let mut results = Vec::new();
    for case in &cases {
        eprint!("{:32}", case.id);
        let result = measure(case, &sides, &options);
        match &result["error"] {
            Value::String(error) => eprintln!("{error}"),
            _ => eprintln!(
                "rust {:>10}  blood {:>10}  {:.2}",
                duration(result["rust"]["best_ns"].as_f64().unwrap()),
                duration(result["blood"]["best_ns"].as_f64().unwrap()),
                result["ratio"].as_f64().unwrap()
            ),
        }
        results.push(result);
    }
    let failed = results.iter().any(|r| r["error"].is_string());
    std::fs::write(out.expect("--out"), serde_json::to_vec_pretty(&json!({ "cases": results })).unwrap()).unwrap();
    if failed {
        std::process::exit(1);
    }
}

/// `pattern` is an id, or a glob with `*`.
fn matches(pattern: &str, id: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == id,
        Some((head, tail)) => {
            id.starts_with(head) && (head.len()..=id.len()).any(|at| matches(tail, &id[at..]))
        }
    }
}

/// Every file `../files.json` lists: its name to the cases and its bytes.
fn files(integra: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(name: String, path: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        if !path.is_dir() {
            out.push((name, std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))));
            return;
        }
        for entry in std::fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let own = entry.file_name().into_string().unwrap();
            walk(if name.is_empty() { own } else { format!("{name}/{own}") }, &entry.path(), out);
        }
    }
    let listed: Value = serde_json::from_slice(&std::fs::read(integra.join("blood/bench/files.json")).unwrap()).unwrap();
    let mut out = Vec::new();
    for (name, path) in listed.as_object().unwrap() {
        walk(name.clone(), &integra.join(path.as_str().unwrap()), &mut out);
    }
    out
}

/// Both sides of a case: the same work, checked, then samples taken in turn, first one side then the other
/// first, so that whatever else the machine does meets both.
fn measure(case: &Case, sides: &[Side; 2], options: &Options) -> Value {
    let params = case.params.to_string();
    let works = sides.each_ref().map(|side| unsafe {
        (side.open)(side.files, case.id.as_ptr(), case.id.len(), params.as_ptr(), params.len())
    });
    let mut checks = Vec::new();
    for turn in 0..CHECKED {
        let [rust, blood] = [0, 1].map(|s| unsafe {
            (sides[s].prepare)(works[s], 1);
            (sides[s].run)(works[s], 1)
        });
        if rust.to_bits() != blood.to_bits() {
            return json!({ "id": case.id, "error": format!("run {turn}: Blood checks {blood} where the Rust has {rust}") });
        }
        checks.push(rust);
    }
    let [state, blood_state] = [0, 1].map(|s| unsafe { (sides[s].state)(works[s]) });
    if state != blood_state {
        return json!({ "id": case.id, "error": format!("Blood leaves {blood_state:016x} where the Rust leaves {state:016x}") });
    }
    let time = |s: usize, runs: u32| unsafe {
        (sides[s].prepare)(works[s], runs);
        let began = Instant::now();
        (sides[s].run)(works[s], runs);
        began.elapsed().as_nanos() as f64
    };
    let runs = [0, 1].map(|s| {
        let (mut spent, mut runs) = (0.0, 0u32);
        while runs < 2 || spent < options.warmup_ms * 1e6 {
            let more = runs.clamp(1, 1000);
            spent += time(s, more);
            runs += more;
        }
        ((options.sample_ms * 1e6 * runs as f64 / spent).ceil() as u32).max(1)
    });
    let mut samples = [Vec::new(), Vec::new()];
    let began = Instant::now();
    for turn in 0..options.samples {
        if turn >= options.fewest && began.elapsed().as_secs_f64() * 1e3 > options.most_ms {
            break;
        }
        for s in [turn % 2, 1 - turn % 2] {
            samples[s].push(time(s, runs[s]) / runs[s] as f64);
        }
    }
    for s in 0..2 {
        unsafe { (sides[s].close)(works[s]) };
    }
    let [rust, blood] = [0, 1].map(|s| {
        let mut sorted = samples[s].clone();
        sorted.sort_by(f64::total_cmp);
        json!({ "best_ns": sorted[0], "median_ns": sorted[sorted.len() / 2], "runs_per_sample": runs[s], "samples": sorted.len() })
    });
    let ratio = blood["best_ns"].as_f64().unwrap() / rust["best_ns"].as_f64().unwrap();
    json!({
        "id": case.id, "title": case.title, "params": case.params, "checks": checks,
        "state": (state != 0).then(|| format!("{state:016x}")),
        "rust": rust, "blood": blood, "ratio": ratio
    })
}

fn duration(ns: f64) -> String {
    match ns {
        _ if ns >= 1e6 => format!("{:.2} ms", ns / 1e6),
        _ if ns >= 1e3 => format!("{:.2} µs", ns / 1e3),
        _ => format!("{ns:.0} ns"),
    }
}
