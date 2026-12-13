//! Octahedral direction encoding, native: integra's `vec::octahedral` and `from_octahedral`
//! against Bevy's `octahedral_encode_signed` / `octahedral_decode_signed` (bevy_mesh, its
//! actual API: Narkowicz's encode, Stubbe's decode), Bevy's held to integra's contract (zero and
//! non-finite vectors to `+Z`, the decode clamped, NaN to `+Z`), the production before
//! warm-fjord-frpr and the published forms (Cigolle et al. 2014). Fixtures, kernels, the f64
//! oracle and the bit-identity check live in `octahedral/common.rs`; the SIMD128 side is
//! `octahedral/wasm.rs` and `js/octahedral.mjs` (three.js's and PlayCanvas's own encodings).
//! Method and tables: `optimizations/vector-math.md`. Bevy 0.20.1 / glam 0.33.12.

#[path = "octahedral/common.rs"]
mod common;

use bevy_math::{Vec2, Vec3};
use common::{DECODE_CASES, DecodeRunner, ENCODE_CASES, EncodeRunner, MAX, V2, V3, decode_agrees, encode_agrees, map};

#[inline]
fn bevy_encode(v: V3) -> V2 {
    bevy_mesh::octahedral_encode_signed(Vec3::from_array(v)).to_array()
}

/// Bevy's encode held to integra's contract: the same fallback test, then its arithmetic.
#[inline]
fn bevy_checked_encode(v: V3) -> V2 {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    if !(l1 > 0.0 && l1 <= f32::MAX) {
        return [0.0; 2];
    }
    bevy_mesh::octahedral_encode_signed(Vec3::from_array(v)).to_array()
}

#[inline]
fn bevy_decode(e: V2) -> V3 {
    bevy_mesh::octahedral_decode_signed(Vec2::from_array(e)).to_array()
}

/// Bevy's decode held to integra's contract: clamped to the square, NaN to `+Z`.
#[inline]
fn bevy_checked_decode(e: V2) -> V3 {
    if e[0].is_nan() || e[1].is_nan() {
        return [0.0, 0.0, 1.0];
    }
    bevy_mesh::octahedral_decode_signed(Vec2::from_array(e).clamp(Vec2::NEG_ONE, Vec2::ONE)).to_array()
}

#[inline(never)]
fn encode_bevy(input: &[V3], out: &mut [V2], runs: usize) {
    map(input, out, runs, bevy_encode);
}

#[inline(never)]
fn encode_bevy_checked(input: &[V3], out: &mut [V2], runs: usize) {
    map(input, out, runs, bevy_checked_encode);
}

#[inline(never)]
fn decode_bevy(input: &[V2], out: &mut [V3], runs: usize) {
    map(input, out, runs, bevy_decode);
}

#[inline(never)]
fn decode_bevy_checked(input: &[V2], out: &mut [V3], runs: usize) {
    map(input, out, runs, bevy_checked_decode);
}

fn now_ns() -> u64 {
    #[repr(C)]
    struct Timespec(i64, i64);
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    let mut time = Timespec(0, 0);
    // SAFETY: The writable Timespec matches the 64-bit ABI of Linux's thread CPU clock.
    assert_eq!(unsafe { clock_gettime(3, &mut time) }, 0);
    time.0 as u64 * 1_000_000_000 + time.1 as u64
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Interleaved samples of the engines whose answers agree with the oracle on `input`.
fn measure<I: Copy, O: Copy>(
    name: &str,
    input: &[I],
    out: &mut [O],
    engines: &[(&str, fn(&[I], &mut [O], usize))],
    agrees: impl Fn(I, O) -> bool,
    quick: bool,
) {
    let (samples, sample_ns) = if quick { (7, 4_000_000) } else { (15, 20_000_000) };
    let count = input.len();
    let mut qualified = Vec::new();
    for &(engine, run) in engines {
        run(input, out, 1);
        if input.iter().zip(out.iter()).all(|(&i, &o)| agrees(i, o)) {
            qualified.push((engine, run));
        } else {
            assert_eq!(engine, "bevy", "{name}/{count}: {engine} differs from the oracle");
            println!("{name},{count},{engine},invalid,invalid");
        }
    }
    let mut time = |run: fn(&[I], &mut [O], usize), runs| {
        let start = now_ns();
        run(input, out, runs);
        now_ns() - start
    };
    let runs: Vec<_> = qualified
        .iter()
        .map(|&(_, run)| {
            let mut n = (MAX / count).max(32);
            while time(run, n) < sample_ns {
                n *= 2;
            }
            n
        })
        .collect();
    let mut times = vec![vec![0.0; samples]; qualified.len()];
    for sample in 0..samples {
        for offset in 0..qualified.len() {
            let i = (sample + offset) % qualified.len();
            times[i][sample] = time(qualified[i].1, runs[i]) as f64 / (count * runs[i]) as f64;
        }
    }
    for ((engine, _), mut values) in qualified.into_iter().zip(times) {
        let ns = median(&mut values);
        values.iter_mut().for_each(|v| *v = (*v - ns).abs());
        println!("{name},{count},{engine},{ns:.3},{:.3}", median(&mut values));
    }
}

fn main() {
    let checksum = common::verify();
    println!("# checksum={checksum:016x}");
    let encoders: [(&str, fn(V3) -> V2); 12] = [
        ("integra", integra_math::vec::octahedral),
        ("original", common::original_encode),
        ("rescued", common::rescued_encode),
        ("guarded", common::guarded_encode),
        ("divided", common::divided_encode),
        ("flushed", common::flushed_encode),
        ("split", common::split_encode),
        ("near", common::near_encode),
        ("previous", common::frozen_encode),
        ("cigolle", common::cigolle_encode),
        ("bevy", bevy_encode),
        ("bevy_checked", bevy_checked_encode),
    ];
    println!("# encoder,worst_error_steps,worst_round_trip_rad,wrong_tiny_inputs");
    for (name, f) in encoders {
        let (worst, turn, wrong) = common::encode_errors(f);
        println!("# {name},{worst:.2},{turn:.3e},{wrong}");
    }
    let decoders: [(&str, fn(V2) -> V3); 6] = [
        ("integra", integra_math::vec::from_octahedral),
        ("original", common::original_decode),
        ("cigolle", common::cigolle_decode),
        ("folded_branch", common::folded_branch_decode),
        ("previous", common::frozen_decode),
        ("bevy", bevy_decode),
    ];
    println!("# decoder,worst_error_steps");
    for (name, f) in decoders {
        println!("# {name},{:.2}", common::decode_errors(f));
    }

    let quick = std::env::var_os("OCTAHEDRAL_QUICK").is_some();
    let research = std::env::var_os("OCTAHEDRAL_RESEARCH").is_some();
    let mut encode: Vec<(&str, EncodeRunner)> = vec![
        ("integra", common::encode_production),
        ("original", common::encode_original),
        ("bevy", encode_bevy),
        ("bevy_checked", encode_bevy_checked),
    ];
    let mut decode: Vec<(&str, DecodeRunner)> = vec![
        ("integra", common::decode_production),
        ("original", common::decode_original),
        ("bevy", decode_bevy),
        ("bevy_checked", decode_bevy_checked),
    ];
    if research {
        encode.extend([
            ("lanes", common::encode_lanes as EncodeRunner),
            ("quotient", common::encode_quotient),
            ("branchless", common::encode_branchless),
            ("branchless_frozen", common::encode_branchless_frozen),
            ("prescaled", common::encode_prescaled),
            ("guarded", common::encode_guarded),
            ("branchless_divided", common::encode_branchless_divided),
            ("flushed", common::encode_flushed),
            ("lanes_divided", common::encode_lanes_divided),
            ("split", common::encode_split),
            ("near", common::encode_near),
            ("previous", common::encode_previous),
            ("divided", common::encode_divided),
            ("cigolle", common::encode_cigolle),
            ("wide", common::encode_wide),
            ("wide_lanes", common::encode_wide_lanes),
            ("barrier", common::encode_barrier),
            ("scaled", common::encode_scaled),
            ("branched", common::encode_branched),
            ("branched_lanes", common::encode_branched_lanes),
            ("common_first", common::encode_common_first),
        ]);
        decode.extend([
            ("cigolle", common::decode_cigolle as DecodeRunner),
            ("nan_first", common::decode_nan_first),
            ("folded_branch", common::decode_folded_branch),
            ("previous", common::decode_previous),
            ("lanes", common::decode_lanes),
        ]);
    }
    // `OCTAHEDRAL_CASES=encode-edges,decode-edges` times only the datasets starting with one of these.
    let only = std::env::var("OCTAHEDRAL_CASES").ok();
    let wanted =
        |dataset: &str| only.as_deref().is_none_or(|list| list.split(',').any(|prefix| dataset.starts_with(prefix)));
    let mut vectors = vec![[0.0; 3]; MAX];
    let mut points = vec![[0.0; 2]; MAX];
    println!("dataset,items,engine,ns_per_item,mad");
    for (case, name) in ENCODE_CASES.into_iter().enumerate() {
        if !wanted(&format!("encode-{name}")) {
            continue;
        }
        common::encode_fixture(case, &mut vectors);
        for count in [1, 32, MAX] {
            measure(&format!("encode-{name}"), &vectors[..count], &mut points[..count], &encode, encode_agrees, quick);
        }
    }
    for (case, name) in DECODE_CASES.into_iter().enumerate() {
        if !wanted(&format!("decode-{name}")) {
            continue;
        }
        common::decode_fixture(case, &mut points);
        for count in [1, 32, MAX] {
            measure(&format!("decode-{name}"), &points[..count], &mut vectors[..count], &decode, decode_agrees, quick);
        }
    }
}
