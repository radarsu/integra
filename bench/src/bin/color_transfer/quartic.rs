//! nectar-urp6's transfer (production until cork-rfxg), frozen. Its `saturate` was not inlinable
//! across crates, so callers outside integra-math paid a call per channel: `inline(never)` keeps
//! that call here, where the bench crate would otherwise inline it.

const DECODE: [[f64; 2]; 128] = anchors(true);
const ENCODE: [[f64; 2]; 256] = anchors(false);
pub static DECODE_BYTES: [f32; 256] = decode_bytes();

#[inline(never)]
fn saturate(x: f32) -> f32 {
    if x > 0.0 { x.min(1.0) } else { 0.0 }
}

#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    decode(saturate(c))
}

#[inline]
pub fn linear_to_srgb(l: f32) -> f32 {
    encode(saturate(l))
}

const fn integer_power(mut base: f64, mut exponent: u32) -> f64 {
    let mut value = 1.0;
    while exponent != 0 {
        if exponent & 1 != 0 {
            value *= base;
        }
        base *= base;
        exponent >>= 1;
    }
    value
}

const fn fractional_power(x: f64, numerator: u32, denominator: u32) -> f64 {
    let (mut lo, mut hi) = (0.0, 2.0);
    let mut step = 0;
    while step < 55 {
        let mid = (lo + hi) * 0.5;
        if integer_power(mid, denominator) < x {
            lo = mid;
        } else {
            hi = mid;
        }
        step += 1;
    }
    integer_power((lo + hi) * 0.5, numerator)
}

const fn anchors<const N: usize>(decode: bool) -> [[f64; 2]; N] {
    let mut table = [[0.0; 2]; N];
    let (numerator, denominator, octaves) = if decode { (12, 5, 5) } else { (5, 12, 10) };
    let first = N - octaves * 16;
    let base = 0x4000 - N as u64;
    let mut i = first;
    while i < N {
        let midpoint = f64::from_bits(((base + i as u64) << 48) | (1 << 47));
        let scale = if decode {
            fractional_power(midpoint / 1.055, numerator, denominator)
        } else {
            1.055 * fractional_power(midpoint, numerator, denominator)
        };
        table[i] = [1.0 / midpoint, scale];
        i += 1;
    }
    table
}

#[inline]
const fn power<const N: usize>(x: f64, table: &[[f64; 2]; N], exponent: f64) -> f64 {
    let [reciprocal, scale] = table[((x.to_bits() >> 48) as usize) & (N - 1)];
    let r = x * reciprocal - 1.0;
    let c2 = exponent * (exponent - 1.0) / 2.0;
    let c3 = c2 * (exponent - 2.0) / 3.0;
    let c4 = c3 * (exponent - 3.0) / 4.0;
    let r2 = r * r;
    let correction = (1.0 + exponent * r) + r2 * (c2 + c3 * r + c4 * r2);
    scale * correction
}

#[inline]
const fn decode(srgb: f32) -> f32 {
    let srgb = srgb as f64;
    select(srgb <= 0.04045, srgb * (1.0 / 12.92), power(srgb + 0.055, &DECODE, 12.0 / 5.0))
}

#[inline]
fn encode(linear: f32) -> f32 {
    let linear = f64::from(linear);
    select(linear <= 0.003_130_8, linear * 12.92, power(linear, &ENCODE, 5.0 / 12.0) - 0.055)
}

#[inline]
const fn select(use_linear: bool, linear: f64, nonlinear: f64) -> f32 {
    let mask = 0u64.wrapping_sub(use_linear as u64);
    f64::from_bits((linear.to_bits() & mask) | (nonlinear.to_bits() & !mask)) as f32
}

const fn decode_bytes() -> [f32; 256] {
    let mut bytes = [0.0; 256];
    let mut i = 0;
    while i < bytes.len() {
        bytes[i] = decode(i as f32 / 255.0);
        i += 1;
    }
    bytes
}
