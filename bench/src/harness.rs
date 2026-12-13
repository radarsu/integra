//! Timing, the same way in both arenas (`js/harness.mjs` is this file's twin): check that every
//! engine did the same work, warm up, calibrate how many runs make a sample, then take the samples
//! interleaved across engines (A B C, B C A, …) so drift, thermals and the rest of the machine hit
//! every engine alike. A case's score per engine is the median time of one run; its noise, the
//! median absolute deviation.

use std::hint::black_box;
use std::time::Instant;

use serde::Serialize;

use crate::{Case, Workload};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Each sample runs the workload for at least this long.
    pub sample_ms: f64,
    pub samples: usize,
    /// Each engine runs this long before it is measured (caches, allocators, branch predictors).
    pub warmup_ms: f64,
}

impl Options {
    pub const FULL: Options = Options { sample_ms: 20.0, samples: 15, warmup_ms: 200.0 };
    pub const QUICK: Options = Options { sample_ms: 4.0, samples: 5, warmup_ms: 30.0 };
}

/// One engine's result on one case.
#[derive(Clone, Debug, Serialize)]
pub struct Timing {
    pub engine: &'static str,
    /// Median time of one run, nanoseconds.
    pub median_ns: f64,
    /// Median absolute deviation of the samples, nanoseconds.
    pub mad_ns: f64,
    pub runs_per_sample: usize,
    pub samples_ns: Vec<f64>,
    pub check: f64,
    /// Its [`Workload::notes`], if it has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<serde_json::Value>,
}

/// Time `engines` (integra first) on `case`. Fails, without timing anything, when an engine's
/// check value disagrees with integra's: then they are not doing the same work.
pub fn measure(
    case: &Case,
    engines: Vec<(&'static str, Box<dyn Workload>)>,
    opts: Options,
) -> Result<Vec<Timing>, String> {
    let mut engines = engines;
    let mut checks = Vec::with_capacity(engines.len());
    for (name, w) in &mut engines {
        w.prepare(1);
        let check = w.run();
        if let Some(&integra) = checks.first() {
            case.agree.check(integra, check).map_err(|e| format!("{}: {name}: {e}", case.id))?;
        }
        checks.push(check);
    }

    // Warm up and estimate one run's time.
    let mut per_run = Vec::with_capacity(engines.len());
    for (_, w) in &mut engines {
        let (mut spent, mut runs) = (0.0, 0usize);
        while runs < 2 || spent < opts.warmup_ms * 1e6 {
            w.prepare(1);
            let t = Instant::now();
            black_box(w.run());
            spent += t.elapsed().as_nanos() as f64;
            runs += 1;
        }
        per_run.push(spent / runs as f64);
    }
    let runs: Vec<usize> = per_run.iter().map(|&ns| ((opts.sample_ms * 1e6 / ns).ceil() as usize).max(1)).collect();

    let mut samples = vec![Vec::with_capacity(opts.samples); engines.len()];
    for s in 0..opts.samples {
        for k in 0..engines.len() {
            let e = (s + k) % engines.len();
            let w = &mut engines[e].1;
            w.prepare(runs[e]);
            let t = Instant::now();
            for _ in 0..runs[e] {
                black_box(w.run());
            }
            samples[e].push(t.elapsed().as_nanos() as f64 / runs[e] as f64);
        }
    }

    let notes: Vec<_> = engines.iter().map(|(_, w)| w.notes()).collect();
    Ok(engines
        .iter()
        .zip(samples)
        .zip(runs)
        .zip(checks)
        .zip(notes)
        .map(|(((((name, _), samples_ns), runs_per_sample), check), notes)| {
            let median_ns = median(&samples_ns);
            let deviations: Vec<f64> = samples_ns.iter().map(|s| (s - median_ns).abs()).collect();
            Timing { engine: name, median_ns, mad_ns: median(&deviations), runs_per_sample, samples_ns, check, notes }
        })
        .collect())
}

pub fn median(values: &[f64]) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => f64::NAN,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) * 0.5,
    }
}
