//! Fixed-exponent sRGB powers evaluated in binary64 before rounding to binary32.

const DECODE: [[f64; 2]; 128] = anchors(true);
const ENCODE: [[f64; 2]; 256] = anchors(false);
pub(super) static DECODE_BYTES: [f32; 256] = decode_bytes();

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
    // All the anchor roots lie in [0, 2]. This bisection runs only at compile time.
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
    // Sixteen midpoint buckets per binary exponent, ending at exponent zero.
    // The smallest nonlinear decode argument has exponent -4 and encode has -9.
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
    // The midpoint bounds |r| by 1/33. The quartic binomial expansion of (1 + r)^exponent
    // then has less than 1e-9 relative error for either exponent before rounding.
    let c2 = exponent * (exponent - 1.0) / 2.0;
    let c3 = c2 * (exponent - 2.0) / 3.0;
    let c4 = c3 * (exponent - 3.0) / 4.0;
    let r2 = r * r;
    let correction = (1.0 + exponent * r) + r2 * (c2 + c3 * r + c4 * r2);
    scale * correction
}

#[inline]
pub(super) const fn decode(srgb: f32) -> f32 {
    let srgb = srgb as f64;
    select(srgb <= 0.04045, srgb * (1.0 / 12.92), power(srgb + 0.055, &DECODE, 12.0 / 5.0))
}

#[inline]
pub(super) fn encode(linear: f32) -> f32 {
    let linear = f64::from(linear);
    select(linear <= 0.003_130_8, linear * 12.92, power(linear, &ENCODE, 5.0 / 12.0) - 0.055)
}

#[inline]
const fn select(use_linear: bool, linear: f64, nonlinear: f64) -> f32 {
    // Both computations are safe for clamped inputs. Select by bits to keep batches that
    // mix values on either side of the cutoff from branching per channel.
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
