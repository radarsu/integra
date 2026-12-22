//! Colour: the sRGB transfer curve (to and from linear light, in floats and bytes) and `#rrggbb`
//! colours.
//!
//! - **The curve** is sRGB's own, piecewise (a line through the darks, a 2.4 power above it), not
//!   a 2.2 gamma: content is authored in sRGB (a colour picker, CSS, an image) and the GPU decodes
//!   an `*UnormSrgb` texture and encodes an sRGB target with exactly this curve, so a colour read
//!   here lands where the GPU puts the same bytes. Every conversion clamps its input to 0..1
//!   first and reads NaN as 0 (as a GPU's `saturate` and a fixed-point target do), so out-of-range
//!   light encodes to black or white rather than to garbage. The shaders' copies (`srgb_decode`,
//!   `srgb_encode` in integra-render's WGSL, the WebGL present program) are this curve.
//! - **Bytes**: [`srgb8_to_linear`] and [`linear_to_srgb8`] are the curve at 8 bits, rounding to
//!   the nearest byte; every byte survives the round trip.
//! - **`#` colours**: [`hex`] reads what CSS writes (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, any
//!   case) and never panics: anything else, non-ASCII text included, is a [`HexError`]. A caller
//!   that wants a stand-in for a bad colour says which itself ([`MISSING`] where it should show).

use std::fmt;

mod srgb8;
mod srgb_transfer;

/// An sRGB-encoded value (0..1) in linear light.
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    srgb_transfer::decode(saturate(c))
}

/// Linear light (0..1) sRGB-encoded.
#[inline]
pub fn linear_to_srgb(l: f32) -> f32 {
    srgb_transfer::encode(saturate(l))
}

/// An sRGB byte in linear light ([`srgb_to_linear`] of `byte / 255`, from a table of all 256).
#[inline]
pub fn srgb8_to_linear(byte: u8) -> f32 {
    srgb_transfer::DECODE_BYTES[byte as usize]
}

/// Linear light as the nearest sRGB byte, half steps rounded up. Uses exact quantization
/// thresholds of the sRGB curve, avoiding the intermediate float rounding of [`linear_to_srgb`].
#[inline]
pub fn linear_to_srgb8(l: f32) -> u8 {
    srgb8::encode(l)
}

/// `x` clamped to 0..1, NaN to 0.
#[inline]
fn saturate(x: f32) -> f32 {
    if x > 0.0 { x.min(1.0) } else { 0.0 }
}

/// What a caller draws in place of a colour it cannot read (linear): magenta, which no content
/// uses, so the mistake shows.
pub const MISSING: [f32; 3] = [1.0, 0.0, 1.0];

/// Why text is not a `#` colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HexError {
    /// It does not start with `#`.
    NoHash,
    /// Not 3, 4, 6 or 8 digits after the `#` (bytes, so a non-ASCII character counts its own).
    Length(usize),
    /// A character after the `#` that is not a hex digit.
    Digit,
    /// An alpha (`#rgba`, `#rrggbbaa`) where only an opaque colour is taken ([`hex_rgb`]).
    Alpha,
}

impl fmt::Display for HexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HexError::NoHash => f.write_str("a colour starts with `#`"),
            HexError::Length(n) => write!(f, "a colour has 3, 4, 6 or 8 hex digits, not {n}"),
            HexError::Digit => f.write_str("a colour's digits are hex (0-9, a-f)"),
            HexError::Alpha => f.write_str("an opaque colour (#rgb or #rrggbb) is wanted here, without alpha"),
        }
    }
}

impl std::error::Error for HexError {}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` (sRGB, as CSS writes it; a short digit `d` is `dd`)
/// as sRGB bytes and alpha; alpha 255 where it has none.
pub fn hex(text: &str) -> Result<[u8; 4], HexError> {
    let digits = text.strip_prefix('#').ok_or(HexError::NoHash)?.as_bytes();
    let value = |d: u8| (d as char).to_digit(16).map(|v| v as u8).ok_or(HexError::Digit);
    let mut out = [255u8; 4];
    match digits.len() {
        n @ (3 | 4) => {
            for (c, &d) in out.iter_mut().zip(&digits[..n]) {
                *c = value(d)? * if crate::fault!("math.hex_short_digit_times_16") { 16 } else { 17 };
            }
        }
        n @ (6 | 8) => {
            for (c, &[high, low]) in out.iter_mut().zip(digits[..n].as_chunks::<2>().0) {
                *c = value(high)? << 4 | value(low)?;
            }
        }
        n => return Err(HexError::Length(n)),
    }
    Ok(out)
}

/// An opaque colour, `#rgb` or `#rrggbb`, as sRGB bytes.
pub fn hex_rgb(text: &str) -> Result<[u8; 3], HexError> {
    let [r, g, b, _] = hex(text)?;
    if matches!(text.len(), 5 | 9) {
        return Err(HexError::Alpha);
    }
    Ok([r, g, b])
}

/// An opaque colour, `#rgb` or `#rrggbb`, in linear light.
pub fn hex_linear(text: &str) -> Result<[f32; 3], HexError> {
    Ok(hex_rgb(text)?.map(srgb8_to_linear))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The curve in f64, apart from the code under test.
    fn decoded(c: f64) -> f64 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    #[test]
    fn every_byte_survives_the_round_trip_and_decodes_as_the_curve_says() {
        for b in 0..=255u8 {
            assert_eq!(linear_to_srgb8(srgb8_to_linear(b)), b);
            let want = decoded(b as f64 / 255.0);
            assert!((srgb8_to_linear(b) as f64 - want).abs() <= want * 1e-6 + 1e-9, "byte {b}");
            assert_eq!(srgb8_to_linear(b), srgb_to_linear(b as f32 / 255.0));
        }
        // The darks are the curve's line, then its 2.4 power: not a 2.2 gamma, which makes byte
        // 16 2.3× too dark.
        assert!((srgb8_to_linear(10) - 10.0 / 255.0 / 12.92).abs() < 1e-7);
        assert!((srgb8_to_linear(16) - 0.005_181).abs() < 1e-6);
        assert!((srgb8_to_linear(128) - 0.215_861).abs() < 1e-5);
    }

    #[test]
    fn encoding_rounds_to_the_nearest_byte_of_the_curve() {
        for i in 0..=100_000u32 {
            let l = i as f32 / 100_000.0;
            let l64 = l as f64;
            let exact = if l64 <= 0.003_130_8 { l64 * 12.92 } else { 1.055 * l64.powf(1.0 / 2.4) - 0.055 } * 255.0;
            let got = linear_to_srgb8(l) as f64;
            // f32 against f64: only a value within a hair of half a step may round the other way.
            assert!((got - exact).abs() <= 0.5 + 1e-3, "linear {l}: {got} for {exact}");
        }
        assert_eq!(linear_to_srgb8(0.5), 188);
    }

    #[test]
    fn encoding_switches_at_each_exact_byte_boundary() {
        for byte in 1..=255 {
            let boundary = decoded((byte as f64 - 0.5) / 255.0);
            let mut bits = (boundary as f32).to_bits();
            if (f32::from_bits(bits) as f64) < boundary {
                bits += 1;
            }
            assert_eq!(linear_to_srgb8(f32::from_bits(bits - 1)), byte - 1, "below byte {byte}");
            assert_eq!(linear_to_srgb8(f32::from_bits(bits)), byte, "at byte {byte}");
            assert_eq!(linear_to_srgb8(f32::from_bits(bits + 1)), byte, "above byte {byte}");
        }
        // Positive, negative, quiet and signaling NaNs, and the lowest finite magnitudes.
        for bits in
            [0x7fc00000, 0x7fffffff, 0x7f800001, 0xffc00000, 0xffffffff, 0xff800001, 0, 1, 0x80000000, 0x80000001]
        {
            assert_eq!(linear_to_srgb8(f32::from_bits(bits)), 0, "bits {bits:08x}");
        }
    }

    #[test]
    fn out_of_range_and_nan_clamp() {
        for (x, edge) in [(-1.0, 0.0), (2.0, 1.0), (f32::NAN, 0.0), (f32::INFINITY, 1.0), (f32::NEG_INFINITY, 0.0)] {
            assert_eq!(linear_to_srgb8(x), linear_to_srgb8(edge), "{x}");
            assert_eq!(linear_to_srgb(x), linear_to_srgb(edge), "{x}");
            assert_eq!(srgb_to_linear(x), srgb_to_linear(edge), "{x}");
        }
        assert_eq!((linear_to_srgb8(-1.0), linear_to_srgb8(2.0)), (0, 255));
    }

    #[test]
    fn hex_reads_every_css_width() {
        assert_eq!(hex("#fff"), Ok([255; 4]));
        assert_eq!(hex("#1d1712"), Ok([0x1d, 0x17, 0x12, 255]));
        assert_eq!(hex("#1D1712"), Ok([0x1d, 0x17, 0x12, 255]));
        assert_eq!(hex("#00000080"), Ok([0, 0, 0, 0x80]));
        assert_eq!(hex("#ff00"), Ok([255, 255, 0, 0]));
        assert_eq!(hex("#a1b"), Ok([0xaa, 0x11, 0xbb, 255]));
        assert_eq!(hex_rgb("#a1b"), Ok([0xaa, 0x11, 0xbb]));
        assert_eq!(hex_linear("#ffffff"), Ok([1.0; 3]));
    }

    #[test]
    fn malformed_colours_are_errors_never_panics() {
        assert_eq!(hex("ff0000"), Err(HexError::NoHash));
        assert_eq!(hex(""), Err(HexError::NoHash));
        assert_eq!(hex("#"), Err(HexError::Length(0)));
        assert_eq!(hex("#ff000"), Err(HexError::Length(5)));
        assert_eq!(hex("#ggg"), Err(HexError::Digit));
        assert_eq!(hex("#-1-1-1"), Err(HexError::Digit));
        assert_eq!(hex("#+f+f+f"), Err(HexError::Digit));
        // Six bytes, three characters: no slicing inside a character.
        assert_eq!(hex("#ééé"), Err(HexError::Digit));
        assert_eq!(hex("#é"), Err(HexError::Length(2)));
        assert_eq!(hex("#日本"), Err(HexError::Digit));
        assert_eq!(hex_rgb("#ff000080"), Err(HexError::Alpha));
        assert_eq!(hex_rgb("#f008"), Err(HexError::Alpha));
        assert!(HexError::Length(5).to_string().contains("not 5"));
    }
}
