//! Blocks for a desktop's GPU. Four channels go as BC7's mode 6 alone (one line through them, its
//! ends to 7 bits a channel and an eighth the four share, 16 steps along it), a normal as BC5 (its x
//! and y, 8 steps each between two bytes of its own).

use super::{Bits, Line, Texels, sixty_fourths};
use crate::tiers::BLOCK_BYTES;

/// Where along its line mode 6's steps are.
static MODE6: [f32; 16] = sixty_fourths([0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64]);

/// Where along its line a BC5 channel's steps are.
static BC5: [f32; 8] = [0.0, 1.0 / 7.0, 2.0 / 7.0, 3.0 / 7.0, 4.0 / 7.0, 5.0 / 7.0, 6.0 / 7.0, 1.0];

/// The nearest `end` mode 6 holds: 7 bits a channel, and one below them that its four channels share.
fn mode6_end(end: [f32; 4]) -> [u8; 4] {
    let [(even, off), (odd, less)] = [0.0f32, 1.0].map(|bit| {
        let held = end.map(|v| ((v - bit) * 0.5 + 0.5).floor().clamp(0.0, 127.0) * 2.0 + bit);
        (held, (0..4).map(|c| (held[c] - end[c]).powi(2)).sum::<f32>())
    });
    (if less < off { odd } else { even }).map(|v| v as u8)
}

/// A block of four channels, as BC7's mode 6.
pub(super) fn mode6(texels: &Texels<4>) -> [u8; BLOCK_BYTES] {
    let mut line = Line::fitted(texels, &MODE6, mode6_end);
    // The first texel's step is written without its top bit: the line runs the way that has it 0.
    if line.steps[0] >= 8 {
        line = line.turned::<16>();
    }
    let mut bits = Bits::default();
    bits.put(1 << 6, 7);
    let [from, to] = line.ends;
    for c in 0..4 {
        bits.put(u32::from(from[c] >> 1), 7);
        bits.put(u32::from(to[c] >> 1), 7);
    }
    bits.put(u32::from(from[0] & 1), 1);
    bits.put(u32::from(to[0] & 1), 1);
    for (i, &step) in line.steps.iter().enumerate() {
        bits.put(u32::from(step), if i == 0 { 3 } else { 4 });
    }
    bits.bits.to_le_bytes()
}

/// A normal's x and y, as BC5.
pub(super) fn bc5(texels: &Texels<4>) -> [u8; BLOCK_BYTES] {
    let mut bits = Bits::default();
    for c in 0..2 {
        channel(&mut bits, &texels.map(|t| [t[c]]));
    }
    bits.bits.to_le_bytes()
}

/// One channel between two bytes, its eight steps from the higher to the lower.
fn channel(bits: &mut Bits, values: &Texels<1>) {
    let mut line = Line::fitted(values, &BC5, |[v]| [(v + 0.5) as u8]);
    if line.ends[0] < line.ends[1] {
        line = line.turned::<8>();
    }
    let [[high], [low]] = line.ends;
    bits.put(u32::from(high), 8);
    bits.put(u32::from(low), 8);
    for step in line.steps {
        // Numbered with the two ends first. Where those are one every texel is at the first.
        bits.put(if high == low { 0 } else { [0, 2, 3, 4, 5, 6, 7, 1][usize::from(step)] }, 3);
    }
}
