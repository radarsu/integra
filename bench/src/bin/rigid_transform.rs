//! Native rigid-transform arena. See OPTIMIZATIONS.md for the paired WASM/JS arena.

#[path = "rigid_transform/common.rs"]
mod common;
#[path = "rigid_transform/research.rs"]
mod research;

use std::time::Instant;

use bevy_math::{Quat, Vec3, Vec3A};
use bevy_transform::components::Transform;
use common::{Case, DATASETS, MAX, Runner, Sample};
use integra_model::{Rigid, V3};

#[inline]
fn bevy_transform(a: &Rigid) -> Transform {
    let q = a.rotation;
    Transform::from_rotation(Quat::from_xyzw(q.x, q.y, q.z, q.w))
        .with_translation(Vec3::from_array(a.translation.to_array()))
}

#[inline]
fn rigid(q: Quat, t: [f32; 3]) -> Rigid {
    let [x, y, z, w] = q.to_array();
    Rigid { rotation: integra_model::Quat { x, y, z, w }, translation: V3::from(t) }
}

#[inline(never)]
fn bevy(case: Case, input: &[Sample], output: &mut [f32], runs: usize) {
    common::run(
        case,
        input,
        output,
        runs,
        |a, p| V3::from(bevy_transform(a).transform_point(Vec3::from_array(p.to_array())).to_array()),
        |a, b| {
            let t = bevy_transform(a).mul_transform(bevy_transform(b));
            rigid(t.rotation, t.translation.to_array())
        },
    );
}

#[inline(never)]
fn bevy_rigid(case: Case, input: &[Sample], output: &mut [f32], runs: usize) {
    let rotation = |a: &Rigid| Quat::from_xyzw(a.rotation.x, a.rotation.y, a.rotation.z, a.rotation.w);
    let point =
        |a: &Rigid, p: V3| rotation(a) * Vec3A::from_array(p.to_array()) + Vec3A::from_array(a.translation.to_array());
    common::run(
        case,
        input,
        output,
        runs,
        |a, p| V3::from(point(a, p).to_array()),
        |a, b| rigid(rotation(a) * rotation(b), point(a, b.translation).to_array()),
    );
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    if std::env::args().any(|arg| arg == "--verify") {
        println!("{:016x}", common::verify());
        return;
    }
    let (samples, sample_ns) =
        if std::env::var_os("RIGID_QUICK").is_some() { (7, 4_000_000.0) } else { (15, 20_000_000.0) };
    let mut engines: Vec<(&str, Runner)> = vec![
        ("production", common::production),
        ("previous", common::previous),
        ("bevy", bevy),
        ("bevy_rigid", bevy_rigid),
    ];
    if std::env::var_os("RIGID_RESEARCH").is_some() {
        engines.extend(research::RUNNERS);
    }
    let mut input = vec![[0.0; 14]; MAX];
    let mut output = vec![0.0; MAX * 7];
    println!("operation,dataset,count,engine,ns_per_transform,mad");
    for (dataset, name) in DATASETS.into_iter().enumerate() {
        common::fixture(dataset, &mut input);
        for case in Case::ALL {
            for count in case.counts() {
                let input = &input[..count];
                let output = &mut output[..count * case.width()];
                for &(_, run) in &engines {
                    run(case, input, output, 1);
                    common::validate(case, input, output);
                }
                let mut time = |run: Runner, runs| {
                    let start = Instant::now();
                    run(case, input, output, runs);
                    start.elapsed().as_nanos() as f64
                };
                let runs: Vec<_> = engines
                    .iter()
                    .map(|&(_, run)| {
                        let mut n = (MAX / count).max(32);
                        while time(run, n) < sample_ns {
                            n *= 2;
                        }
                        n
                    })
                    .collect();
                let mut times = vec![vec![0.0; samples]; engines.len()];
                for s in 0..samples {
                    for offset in 0..engines.len() {
                        let i = (s + offset) % engines.len();
                        times[i][s] = time(engines[i].1, runs[i]) / (count * runs[i]) as f64;
                    }
                }
                for ((engine, _), mut values) in engines.iter().zip(times) {
                    let ns = median(&mut values);
                    for value in &mut values {
                        *value = (*value - ns).abs();
                    }
                    let mad = median(&mut values);
                    println!("{},{name},{count},{engine},{ns:.3},{mad:.3}", case.name());
                }
            }
        }
    }
}
