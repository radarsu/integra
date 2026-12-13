use integra_math::color::{linear_to_srgb, linear_to_srgb8, srgb_to_linear, srgb8_to_linear};
use std::hint::black_box;
use std::sync::OnceLock;

#[path = "quartic.rs"]
pub mod quartic;

pub const MAX: usize = 4096;

#[derive(Clone, Copy)]
pub enum Op {
    Decode,
    Encode,
    Bytes,
}

/// Floats uniform below a bound, or out of range: -0.125..1.125 with both NaN signs, both
/// infinities and 0 and 1 exactly, which the contract clamps (NaN to 0).
#[derive(Clone, Copy, PartialEq)]
pub enum Spread {
    Below(f32),
    Clamped,
}

pub const CASES: [(&str, Op, Spread); 7] = [
    ("decode", Op::Decode, Spread::Below(1.0)),
    ("decode_toe", Op::Decode, Spread::Below(0.12)),
    ("encode", Op::Encode, Spread::Below(1.0)),
    ("encode_toe", Op::Encode, Spread::Below(0.01)),
    ("decode_bytes", Op::Bytes, Spread::Below(1.0)),
    ("decode_clamped", Op::Decode, Spread::Clamped),
    ("encode_clamped", Op::Encode, Spread::Clamped),
];

pub fn fixture(case: usize, input: &mut [[u32; 3]]) {
    let (_, op, spread) = CASES[case];
    let mut seed = 17u32;
    for pixel in input {
        *pixel = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let unit = (seed >> 8) as f32 * (1.0 / 16_777_216.0);
            match (op, spread) {
                (Op::Bytes, _) => seed >> 24,
                (_, Spread::Below(scale)) => (unit * scale).to_bits(),
                (_, Spread::Clamped) => match seed & 127 {
                    0 => 0x7fc0_0000,
                    1 => 0xffc0_0000,
                    2 => f32::INFINITY.to_bits(),
                    3 => f32::NEG_INFINITY.to_bits(),
                    4 => 0,
                    5 => 1.0f32.to_bits(),
                    _ => (unit * 1.25 - 0.125).to_bits(),
                },
            }
        });
    }
}

/// `x` clamped to 0..1, NaN to 0: what integra's contract adds, charged to the engines that
/// lack it on the clamped cases.
#[inline]
pub fn saturate(x: f32) -> f32 {
    if x > 0.0 { x.min(1.0) } else { 0.0 }
}

#[inline]
pub fn previous_decode(c: f32) -> f32 {
    let c = if c > 0.0 { c.min(1.0) } else { 0.0 };
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[inline]
pub fn previous_encode(l: f32) -> f32 {
    let l = if l > 0.0 { l.min(1.0) } else { 0.0 };
    if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

#[inline]
fn previous_bytes(byte: u8) -> f32 {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|b| previous_decode(b as f32 / 255.0)))[byte as usize]
}

pub fn reference(op: Op, word: u32) -> f32 {
    let x = match op {
        Op::Bytes => word as f32 / 255.0,
        _ => f32::from_bits(word),
    };
    let x = f64::from(x).max(0.0).min(1.0);
    let out = match op {
        Op::Decode | Op::Bytes if x <= 0.04045 => x / 12.92,
        Op::Decode | Op::Bytes => ((x + 0.055) / 1.055).powf(2.4),
        Op::Encode if x <= 0.003_130_8 => x * 12.92,
        Op::Encode => 1.055 * x.powf(1.0 / 2.4) - 0.055,
    };
    out as f32
}

/// The integra engines, in the order `repeat` takes them: the power-curve code before
/// nectar-urp6, nectar-urp6's quartic with its out-of-line clamp, and production.
pub const ENGINES: [&str; 3] = ["previous", "quartic", "integra"];

#[inline(never)]
pub fn repeat(op: Op, engine: usize, input: &[[u32; 3]], out: &mut [[f32; 3]], runs: usize) {
    match (op, engine) {
        (Op::Decode, 0) => map(input, out, runs, |x| previous_decode(f32::from_bits(x))),
        (Op::Decode, 1) => map(input, out, runs, |x| quartic::srgb_to_linear(f32::from_bits(x))),
        (Op::Decode, _) => map(input, out, runs, |x| srgb_to_linear(f32::from_bits(x))),
        (Op::Encode, 0) => map(input, out, runs, |x| previous_encode(f32::from_bits(x))),
        (Op::Encode, 1) => map(input, out, runs, |x| quartic::linear_to_srgb(f32::from_bits(x))),
        (Op::Encode, _) => map(input, out, runs, |x| linear_to_srgb(f32::from_bits(x))),
        (Op::Bytes, 0) => map(input, out, runs, |x| previous_bytes(x as u8)),
        (Op::Bytes, 1) => map(input, out, runs, |x| quartic::DECODE_BYTES[x as u8 as usize]),
        (Op::Bytes, _) => map(input, out, runs, |x| srgb8_to_linear(x as u8)),
    }
}

#[inline]
pub fn map(input: &[[u32; 3]], out: &mut [[f32; 3]], runs: usize, color: impl Fn(u32) -> f32) {
    for _ in 0..runs {
        for (&pixel, slot) in black_box(input).iter().zip(black_box(&mut *out)) {
            *slot = pixel.map(&color);
        }
    }
}

pub fn verify() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |bits: u32| hash = (hash ^ u64::from(bits)).wrapping_mul(0x100_0000_01b3);
    for (name, op, cutoff, old, frozen, new) in [
        (
            "decode",
            Op::Decode,
            0.04045f32,
            previous_decode as fn(f32) -> f32,
            quartic::srgb_to_linear as fn(f32) -> f32,
            srgb_to_linear as fn(f32) -> f32,
        ),
        ("encode", Op::Encode, 0.003_130_8, previous_encode, quartic::linear_to_srgb, linear_to_srgb),
    ] {
        let start = cutoff.to_bits() - 2;
        let end = 1.0f32.to_bits();
        let (mut worst, mut old_worst, mut rounded_differences) = (0, 0, 0);
        // Exhaust the nonlinear branch, both sides of the join, and a stride through the rest.
        // The linear branch evaluates the reference expression directly in binary64.
        let inputs = (0..start).step_by(1021).chain(start..=end).chain([
            1,
            0x007fffff,
            0x00800000,
            end + 1,
            0x7f800000,
            0x7f800001,
            0x80000000,
            0xbf800000,
            0xff800000,
            0xffc00000,
        ]);
        let mut count = 0;
        for bits in inputs {
            let x = f32::from_bits(bits);
            let want = reference(op, bits).to_bits();
            let got = new(x).to_bits();
            assert!(got.abs_diff(want) <= 1, "{name} {x:?}: bits {got:08x} vs {want:08x}");
            assert_eq!(frozen(x).to_bits(), got, "{name} {x:?}: nectar-urp6 bits");
            worst = worst.max(got.abs_diff(want));
            old_worst = old_worst.max(old(x).to_bits().abs_diff(want));
            rounded_differences += usize::from(got != want);
            mix(got);
            count += 1;
        }
        eprintln!(
            "{name}: {count} cases, max {worst} ULP vs oracle, {rounded_differences} rounding differences, previous max {old_worst} ULP"
        );
    }

    let (mut changed_bytes, mut changed_painted, mut changed_raster) = (0, 0, 0);
    for c in 0..=255u8 {
        let decoded = srgb8_to_linear(c);
        assert_eq!(decoded, srgb_to_linear(f32::from(c) / 255.0));
        assert_eq!(decoded, quartic::DECODE_BYTES[usize::from(c)]);
        assert_eq!(linear_to_srgb8(decoded), c);
        assert_eq!(decoded, reference(Op::Bytes, u32::from(c)));
        changed_bytes += usize::from(decoded != previous_bytes(c));
        mix(decoded.to_bits());
        for a in 0..=255u8 {
            let alpha = f32::from(a) / 255.0;
            let previous = linear_to_srgb8(previous_bytes(c) * alpha);
            let painted = linear_to_srgb8(decoded * alpha);
            assert_eq!(painted, linear_to_srgb8(reference(Op::Bytes, u32::from(c)) * alpha));
            changed_painted += usize::from(painted != previous);
            mix(u32::from(painted));
            if c <= a && a != 0 {
                let straight = (f32::from(c) / 255.0) / alpha;
                let raster = linear_to_srgb8(srgb_to_linear(straight) * alpha);
                assert_eq!(raster, linear_to_srgb8(reference(Op::Decode, straight.to_bits()) * alpha));
                changed_raster += usize::from(raster != linear_to_srgb8(previous_decode(straight) * alpha));
                mix(u32::from(raster));
            }
        }
    }
    eprintln!(
        "byte LUT changes: {changed_bytes}; painted byte/alpha changes: {changed_painted}; raster changes: {changed_raster}"
    );
    hash
}
