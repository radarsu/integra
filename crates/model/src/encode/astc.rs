//! Blocks for a phone's GPU: ASTC of 4×4 texels, a step along its line for each, the block never in
//! parts. One of a single colour says just that. Four channels go as one line of three where a block
//! is opaque (16 steps, its ends to 192 levels a channel), else of four (12 steps, 96 levels). A
//! normal's x and y go on a line each (5 steps, 48 levels) or, where that is nearer (a smooth swell, a
//! ridge), on one (16 steps, 192 levels): in red and green with blue nothing, as a pack's encoder has
//! them.
//!
//! What an end is to is not a choice: a reader takes the finest that fits beside the steps. From the
//! Khronos Data Format Specification, chapter 23.

use super::{Bits, Line, Texels, sixty_fourths};
use crate::tiers::BLOCK_BYTES;

/// How a block shares its bits out between a line's `N` steps and its ends.
struct Layout<const N: usize> {
    /// The block's first bits, which say so.
    mode: u32,
    /// Where along its line each step is, and the number that stands for it.
    weights: [f32; N],
    codes: [u8; N],
    steps: Digits,
    ends: Ends,
}

/// Three channels.
static OPAQUE: Layout<16> = Layout {
    mode: 0x242,
    weights: sixty_fourths([0, 4, 8, 12, 17, 21, 25, 29, 35, 39, 43, 47, 52, 56, 60, 64]),
    codes: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    steps: Digits { below: 4, of: Base::Two },
    ends: Ends::new(6),
};

/// Four channels.
static CLEAR: Layout<12> = Layout {
    mode: 0x251,
    weights: sixty_fourths([0, 5, 11, 17, 23, 28, 36, 41, 47, 53, 59, 64]),
    codes: [0, 4, 8, 2, 6, 10, 11, 7, 3, 9, 5, 1],
    steps: Digits { below: 2, of: Base::Three },
    ends: Ends::new(5),
};

/// Two channels, each its own line.
static APART: Layout<5> = Layout {
    mode: 0x452,
    weights: sixty_fourths([0, 16, 32, 48, 64]),
    codes: [0, 1, 2, 3, 4],
    steps: Digits { below: 0, of: Base::Five },
    ends: Ends::new(4),
};

/// How numbers are packed: each its lowest bits (`below` of them) as they are, what is above those a
/// digit that shares bits with its neighbours'.
struct Digits {
    below: u32,
    of: Base,
}

enum Base {
    /// No digit.
    Two,
    /// Five digits in 8 bits.
    Three,
    /// Three in 7.
    Five,
}

/// The levels an end's channels go to: three times a power of two, evenly over a byte.
struct Ends {
    digits: Digits,
    /// The level nearest each byte: the number that stands for it, and the byte it is read as.
    nearest: [(u8, u8); 256],
}

impl Ends {
    /// Of `3 << below` levels (`below` from 4 to 6).
    const fn new(below: u32) -> Ends {
        let mut nearest = [(0, 0); 256];
        let mut byte = 0;
        while byte < 256 {
            let (mut code, mut least) = (0, 256);
            while code < 3 << below {
                let level = Ends::level(below, code);
                if level.abs_diff(byte) < least {
                    least = level.abs_diff(byte);
                    nearest[byte as usize] = (code as u8, level as u8);
                }
                code += 1;
            }
            byte += 1;
        }
        Ends { digits: Digits { below, of: Base::Three }, nearest }
    }

    /// The byte `code` is read as: its digit and its bits but the lowest say how far from an end of
    /// the range, the lowest from which.
    const fn level(below: u32, code: u32) -> u32 {
        let high = (code & ((1 << below) - 1)) >> 1;
        let far = (code >> below) * (22 >> (below - 4)) + (high << (10 - below) | high >> (2 * (below - 4)));
        if code & 1 == 0 { far >> 2 } else { 0x80 | (far ^ 0x1ff) >> 2 }
    }

    /// The nearest end there is to `end`, as it is read.
    #[inline(always)]
    fn held<const C: usize>(&self, end: [f32; C]) -> [u8; C] {
        end.map(|v| self.nearest[usize::from((v + 0.5) as u8)].1)
    }
}

/// How a block says its line's ends: both of them, channel by channel.
#[derive(Clone, Copy)]
enum Colors {
    Three = 8,
    Four = 12,
}

/// Four channels.
pub(super) fn channels(texels: &Texels<4>) -> [u8; BLOCK_BYTES] {
    if let Some(color) = one(texels) {
        return even(color);
    }
    if texels.iter().all(|t| t[3] == 255.0) {
        let line = OPAQUE.fitted(&texels.map(|[r, g, b, _]| [r, g, b]));
        let [[r, g, b], [to_r, to_g, to_b]] = line.ends;
        return OPAQUE.block(Colors::Three, &[r, to_r, g, to_g, b, to_b], &line.steps).to_le_bytes();
    }
    let line = CLEAR.fitted(texels);
    let [[r, g, b, a], [to_r, to_g, to_b, to_a]] = line.ends;
    CLEAR.block(Colors::Four, &[r, to_r, g, to_g, b, to_b, a, to_a], &line.steps).to_le_bytes()
}

/// A normal's x and y.
pub(super) fn normal(texels: &Texels<4>) -> [u8; BLOCK_BYTES] {
    let texels = &texels.map(|[x, y, ..]| [x, y]);
    if let Some([x, y]) = one(texels) {
        return even([x, y, 0.0, 255.0]);
    }
    let [x, y] = [0, 1].map(|c| APART.fitted(&texels.map(|t| [t[c]])));
    let both = OPAQUE.fitted(texels);
    let block = if both.off < x.off + y.off {
        let [[x, y], [to_x, to_y]] = both.ends;
        OPAQUE.block(Colors::Three, &[x, to_x, y, to_y, 0, 0], &both.steps)
    } else {
        let steps: [u8; 32] = std::array::from_fn(|i| [x.steps, y.steps][i % 2][i / 2]);
        let ([[from_x], [to_x]], [[from_y], [to_y]]) = (x.ends, y.ends);
        // The channel whose steps are the second of each two (green, 1) is said right below them.
        APART.block(Colors::Three, &[from_x, to_x, from_y, to_y, 0, 0], &steps) | 1 << (128 - 75 - 2)
    };
    block.to_le_bytes()
}

/// The colour `texels` all are, if they are one.
#[inline(always)]
fn one<const C: usize>(texels: &Texels<C>) -> Option<[f32; C]> {
    texels.iter().all(|t| *t == texels[0]).then_some(texels[0])
}

/// A block of one colour, exactly.
fn even(color: [f32; 4]) -> [u8; BLOCK_BYTES] {
    let mut bits = Bits { bits: 0xffff_ffff_ffff_fdfc, at: 64 };
    color.iter().for_each(|v| bits.put(*v as u32 * 257, 16));
    bits.bits.to_le_bytes()
}

impl<const N: usize> Layout<N> {
    /// The line it holds near `texels`, from its darker end: the other way round, a reader takes the
    /// ends of a line for said otherwise.
    #[inline(always)]
    fn fitted<const C: usize>(&self, texels: &Texels<C>) -> Line<C> {
        let line = Line::fitted(texels, &self.weights, |end| self.ends.held(end));
        // Not counting how clear they are.
        let [from, to] = line.ends.map(|end| end.iter().take(3).map(|&v| u32::from(v)).sum::<u32>());
        if from > to { line.turned::<N>() } else { line }
    }

    /// The block of a line between `ends` (as they are read; the two of each channel one after the
    /// other), its texels at `steps`.
    #[inline(always)]
    fn block(&self, colors: Colors, ends: &[u8], steps: &[u8]) -> u128 {
        let mut bits = Bits::default();
        bits.put(self.mode, 11);
        // One part.
        bits.put(0, 2);
        bits.put(colors as u32, 4);
        bits.digits(&self.ends.digits, ends, |v| self.ends.nearest[usize::from(v)].0);
        // The steps lie at the block's end, from its last bit down.
        let mut last = Bits::default();
        last.digits(&self.steps, steps, |step| self.codes[usize::from(step)]);
        bits.bits | last.bits.reverse_bits()
    }
}

impl Bits {
    /// The number `said` has for each of `values`, one after another, those that share bits in groups.
    #[inline(always)]
    fn digits(&mut self, digits: &Digits, values: &[u8], said: impl Fn(u8) -> u8) {
        // The bits each digit of a group brings.
        let brought: &[u32] = match digits.of {
            Base::Two => &[0],
            Base::Three => &[2, 2, 1, 2, 1],
            Base::Five => &[3, 2, 2],
        };
        for group in values.chunks(brought.len()) {
            let numbers: [u32; 5] = std::array::from_fn(|i| group.get(i).map_or(0, |&v| u32::from(said(v))));
            let [a, b, c, d, e] = numbers.map(|number| number >> digits.below);
            let mut shared = match digits.of {
                Base::Two => 0,
                Base::Three => threes([a, b, c, d, e]),
                Base::Five => fives([a, b, c]),
            };
            for (number, wide) in numbers.iter().zip(brought).take(group.len()) {
                self.put(number & ((1 << digits.below) - 1), digits.below);
                self.put(shared & ((1 << wide) - 1), *wide);
                shared >>= wide;
            }
        }
    }
}

/// Five digits of base three in 8 bits. What stands for the last of them is nothing where they are
/// nothing, so a group that is not full is cut off after its own.
fn threes([a, b, c, d, e]: [u32; 5]) -> u32 {
    let low = match (b, c) {
        (2, 2) => 0b1100 | a,
        (_, 2) => b << 4 | a << 2 | 0b11,
        _ => c << 4 | b << 2 | a,
    };
    match (d, e) {
        (2, 2) => (low & 0b11100) << 3 | 0b11100 | low & 0b11,
        (_, 2) => d << 7 | 0b11 << 5 | low,
        _ => e << 7 | d << 5 | low,
    }
}

/// Three digits of base five in 7 bits, as [`threes`].
fn fives([a, b, c]: [u32; 3]) -> u32 {
    if (a, b) == (4, 4) {
        return if c == 4 { 0b111 } else { c << 3 | 0b110 };
    }
    let low = if b == 4 { a << 3 | 0b101 } else { b << 3 | a };
    if c == 4 { (!low & 0b110) << 4 | low & 0b11001 | 0b110 } else { c << 5 | low }
}
