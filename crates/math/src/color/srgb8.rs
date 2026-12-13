//! Exact linear-f32 → sRGB8 quantization. Positive floats sort by their unsigned bits.
//! Index with the exponent and high seven mantissa bits; every bucket contains at most one
//! byte boundary, so its entry holds the lower byte less the boundary, and adding the input's
//! bits carries into the byte exactly at the boundary. A clamp, one load, one add and one shift
//! replace a power function and float-to-integer rounding, without a branch.
//!
//! Float-bit indexing follows Giesen's table approach (https://gist.github.com/rygorous/2203834),
//! but exact decision thresholds replace interpolation. The curve is defined by the ICC:
//! https://registry.color.org/rgb-registry/srgb

// First f32 at or above inverse_sRGB((byte - 0.5) / 255), bytes 1..=255.
// Generated independently at 100 and 160 decimal digits; see scripts/math/srgb8.py.
const THRESHOLDS: [u32; 255] = [
    0x391f22b4, 0x39eeb40e, 0x3a46eb61, 0x3a8b3e5e, 0x3ab3070b, 0x3adacfb8, 0x3b014c33, 0x3b153089, 0x3b2914df,
    0x3b3cf936, 0x3b50f2d1, 0x3b65fb9b, 0x3b7c3403, 0x3b89d060, 0x3b962333, 0x3ba314bd, 0x3bb0a731, 0x3bbedcb7,
    0x3bcdb76d, 0x3bdd3967, 0x3bed64af, 0x3bfe3b46, 0x3c07df91, 0x3c10f91b, 0x3c1a6b32, 0x3c2436c8, 0x3c2e5cc7,
    0x3c38de1a, 0x3c43bba4, 0x3c4ef648, 0x3c5a8ee4, 0x3c668654, 0x3c72dd71, 0x3c7f950f, 0x3c865702, 0x3c8d148f,
    0x3c940396, 0x3c9b247c, 0x3ca277a6, 0x3ca9fd78, 0x3cb1b653, 0x3cb9a298, 0x3cc1c2a9, 0x3cca16e3, 0x3cd29fa4,
    0x3cdb5d4b, 0x3ce45032, 0x3ced78b5, 0x3cf6d72e, 0x3d0035fc, 0x3d051bb4, 0x3d0a1cec, 0x3d0f39d0, 0x3d14728a,
    0x3d19c745, 0x3d1f382c, 0x3d24c567, 0x3d2a6f22, 0x3d303584, 0x3d3618b7, 0x3d3c18e4, 0x3d423632, 0x3d4870ca,
    0x3d4ec8d2, 0x3d553e73, 0x3d5bd1d3, 0x3d628318, 0x3d69526a, 0x3d703fee, 0x3d774bca, 0x3d7e7624, 0x3d82df90,
    0x3d869372, 0x3d8a56cb, 0x3d8e29ab, 0x3d920c27, 0x3d95fe4f, 0x3d9a0035, 0x3d9e11ec, 0x3da23384, 0x3da66510,
    0x3daaa6a0, 0x3daef847, 0x3db35a15, 0x3db7cc1b, 0x3dbc4e6b, 0x3dc0e114, 0x3dc58429, 0x3dca37b9, 0x3dcefbd6,
    0x3dd3d08f, 0x3dd8b5f5, 0x3dddac19, 0x3de2b30a, 0x3de7cad9, 0x3decf395, 0x3df22d50, 0x3df77817, 0x3dfcd3fc,
    0x3e012087, 0x3e03dfae, 0x3e06a77b, 0x3e0977f6, 0x3e0c5126, 0x3e0f3314, 0x3e121dc5, 0x3e151143, 0x3e180d95,
    0x3e1b12c2, 0x3e1e20d1, 0x3e2137cb, 0x3e2457b6, 0x3e278099, 0x3e2ab27d, 0x3e2ded68, 0x3e313161, 0x3e347e70,
    0x3e37d49c, 0x3e3b33ec, 0x3e3e9c67, 0x3e420e15, 0x3e4588fb, 0x3e490d22, 0x3e4c9a90, 0x3e50314c, 0x3e53d15d,
    0x3e577aca, 0x3e5b2d9a, 0x3e5ee9d4, 0x3e62af7e, 0x3e667e9f, 0x3e6a573e, 0x3e6e3962, 0x3e722511, 0x3e761a52,
    0x3e7a192c, 0x3e7e21a5, 0x3e8119e2, 0x3e8327c7, 0x3e853a86, 0x3e875222, 0x3e896e9d, 0x3e8b8ffc, 0x3e8db641,
    0x3e8fe170, 0x3e92118b, 0x3e944696, 0x3e968095, 0x3e98bf89, 0x3e9b0377, 0x3e9d4c62, 0x3e9f9a4c, 0x3ea1ed38,
    0x3ea4452b, 0x3ea6a226, 0x3ea9042e, 0x3eab6b44, 0x3eadd76d, 0x3eb048aa, 0x3eb2bf00, 0x3eb53a71, 0x3eb7bb00,
    0x3eba40b1, 0x3ebccb85, 0x3ebf5b81, 0x3ec1f0a7, 0x3ec48af9, 0x3ec72a7c, 0x3ec9cf32, 0x3ecc791e, 0x3ecf2842,
    0x3ed1dca2, 0x3ed49641, 0x3ed75521, 0x3eda1946, 0x3edce2b2, 0x3edfb168, 0x3ee2856a, 0x3ee55ebd, 0x3ee83d63,
    0x3eeb215d, 0x3eee0ab1, 0x3ef0f95f, 0x3ef3ed6b, 0x3ef6e6d8, 0x3ef9e5a8, 0x3efce9de, 0x3efff37e, 0x3f018145,
    0x3f030b82, 0x3f049877, 0x3f062827, 0x3f07ba92, 0x3f094fb9, 0x3f0ae79f, 0x3f0c8244, 0x3f0e1faa, 0x3f0fbfd2,
    0x3f1162be, 0x3f13086e, 0x3f14b0e4, 0x3f165c22, 0x3f180a29, 0x3f19bafa, 0x3f1b6e96, 0x3f1d24ff, 0x3f1ede36,
    0x3f209a3c, 0x3f225913, 0x3f241abc, 0x3f25df38, 0x3f27a689, 0x3f2970af, 0x3f2b3dad, 0x3f2d0d83, 0x3f2ee032,
    0x3f30b5bd, 0x3f328e24, 0x3f346968, 0x3f36478b, 0x3f38288f, 0x3f3a0c73, 0x3f3bf33a, 0x3f3ddce5, 0x3f3fc975,
    0x3f41b8eb, 0x3f43ab48, 0x3f45a08f, 0x3f4798bf, 0x3f4993db, 0x3f4b91e3, 0x3f4d92d8, 0x3f4f96bd, 0x3f519d92,
    0x3f53a758, 0x3f55b411, 0x3f57c3be, 0x3f59d65f, 0x3f5bebf7, 0x3f5e0486, 0x3f60200e, 0x3f623e90, 0x3f64600c,
    0x3f668485, 0x3f68abfb, 0x3f6ad670, 0x3f6d03e5, 0x3f6f345a, 0x3f7167d2, 0x3f739e4d, 0x3f75d7cc, 0x3f781451,
    0x3f7a53dd, 0x3f7c9671, 0x3f7edc0e,
];

// Floor of the first threshold's bit pattern at a 16-bit bucket boundary: everything up to it
// encodes to 0. The last bucket starts at 1.0, which encodes to 255.
const BASE: u32 = THRESHOLDS[0] & !0xffff;
const ONE: u32 = 1.0f32.to_bits();
const BUCKETS: usize = ((ONE - BASE) >> 16) as usize + 1;
// A power of two, so a mask bounds the index without a comparison. The slots past the last
// bucket are never reached.
const SLOTS: usize = BUCKETS.next_power_of_two();
static TABLE: [u32; SLOTS] = table();

const fn table() -> [u32; SLOTS] {
    let mut entries = [0; SLOTS];
    let mut byte = 0;
    let mut bucket = 0;
    while bucket < SLOTS {
        let start = BASE.wrapping_add((bucket as u32) << 16);
        while byte < THRESHOLDS.len() && THRESHOLDS[byte] <= start {
            byte += 1;
        }
        // 65536 marks a bucket with no crossing: no 16-bit mantissa tail reaches it. A crossing
        // at the bucket's start was taken by the loop above, so a boundary is at least 1.
        let mut boundary = 65536;
        if byte < THRESHOLDS.len() && THRESHOLDS[byte] - start < boundary {
            boundary = THRESHOLDS[byte] - start;
            assert!(byte + 1 == THRESHOLDS.len() || THRESHOLDS[byte + 1] >= start + 65536);
        }
        // Adding the input's bits leaves (byte << 17) + 2^17 - boundary + tail, where tail is
        // its low sixteen bits: bit 17 carries exactly when tail >= boundary, and never twice.
        entries[bucket] = (((byte as u32) << 17) + (1 << 17) - boundary).wrapping_sub(start);
        bucket += 1;
    }
    entries
}

#[inline]
pub(super) fn encode(linear: f32) -> u8 {
    let bits = clamped_bits(linear);
    (TABLE[(bits.wrapping_sub(BASE) >> 16) as usize & (SLOTS - 1)].wrapping_add(bits) >> 17) as u8
}

// The bits of `linear` clamped to those of BASE and ONE: NaN, negative values (-0 included) and
// everything up to BASE, which all encode to 0, become BASE; infinity and everything above 1
// become ONE, which encodes to 255. Natively that is two float instructions (maxss, minss).
// WebAssembly's f32.max and f32.min propagate NaN, and in V8 the fix-up costs like a branch that
// mispredicts on batches mixing in out-of-range values, so there the bits are clamped as
// integers instead. Both give the same bits for every input.
#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn clamped_bits(linear: f32) -> u32 {
    linear.max(f32::from_bits(BASE)).min(1.0).to_bits()
}

#[cfg(target_arch = "wasm32")]
#[inline]
fn clamped_bits(linear: f32) -> u32 {
    // As signed integers, positive floats sort by their bits and negative ones below them all,
    // so the lower clamp takes the negatives. Positive NaNs sort above infinity: send them low.
    let bits = linear.to_bits() as i32;
    let bits = if bits > f32::INFINITY.to_bits() as i32 { 0 } else { bits };
    bits.clamp(BASE as i32, ONE as i32) as u32
}
