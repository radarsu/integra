//! Identical native/WASM full-domain samples and quadrant neighbours.
pub fn checksum(mut checked: impl FnMut(f32) -> u64) -> u64 {
    let mut checksum = 0u64;
    // Odd multiplication permutes 32-bit integers, distributing samples over both signs and
    // every exponent and mantissa region, including NaNs, infinities and subnormals.
    for i in 0..1u32 << 24 {
        checksum = checksum.rotate_left(7) ^ checked(f32::from_bits(i.wrapping_mul(0x9e3779b9)));
    }
    for bits in [
        0, 1, 0x80000000, 0x80000001, 0x7f7fffff, 0xff7fffff, 0x7f800000, 0xff800000, 0x7f800001, 0xff800001,
        0x7fc00000, 0xffc00000,
    ] {
        checksum = checksum.rotate_left(7) ^ checked(f32::from_bits(bits));
    }
    // Neighbours of quadrant changes and round-to-even ties throughout the tested angle range.
    for k in -4096..=4096 {
        for angle in [k as f64 * std::f64::consts::FRAC_PI_2, (k as f64 + 0.5) * std::f64::consts::FRAC_PI_2] {
            let x = angle as f32;
            for x in [x.next_down(), x, x.next_up()] {
                checksum = checksum.rotate_left(7) ^ checked(x);
            }
        }
    }
    checksum
}
