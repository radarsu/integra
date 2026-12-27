//! Block-compressing a model's surface maps on the device that draws it ([`compress`]), without a
//! native encoder: a browser's worker, once it has decoded an asset's RGBA8 maps. Those are JPEG and
//! PNG on the way, a half to an eighth of what the same maps weigh as blocks, and uncompressed on the
//! GPU four times what blocks take: packed so and compressed on arrival, a model is small in both.
//!
//! Colour and occlusion-roughness-metalness go as BC7's mode 6 alone (one line through a block's
//! four channels, its ends to 7 bits and a shared eighth, 16 steps along it), normals as BC5
//! (their x and y, 8 steps each between two bytes of its own). A pack's encoder (`integra-assets`'
//! `blocks`, native) tries every mode of BC7 instead: it keeps a block of two unlike colours better,
//! at many times the work. Each block is fitted the same way: a line through its texels' spread, each
//! texel to its nearest step, the ends then moved to where they serve those steps best (least
//! squares), kept if that is nearer. ASTC has no encoder here: a device that takes only that is sent
//! packed blocks, or draws RGBA8.

use crate::bake::Textures;
use crate::tiers::{self, BLOCK, BLOCK_BYTES, BlockFormat, Blocks};

/// How many times a block's ends are moved to serve its texels' steps better.
const REFITS: usize = 2;

/// `maps` and their whole mip chain ([`tiers::chain`]) as [`BlockFormat::Bc7`]; given back where they
/// are not whole blocks (a pack's always are, [`tiers::at_most`]).
pub fn compress(maps: Textures) -> Result<Blocks, Textures> {
    let (width, height) = (maps.width, maps.height);
    if !width.is_multiple_of(BLOCK) || !height.is_multiple_of(BLOCK) {
        return Err(maps);
    }
    let levels = tiers::chain(maps);
    let each = |map: fn(&Textures) -> &[u8], block: fn(&Texels) -> [u8; BLOCK_BYTES]| -> Vec<Vec<u8>> {
        levels.iter().map(|level| encoded(map(level), level.width, level.height, block)).collect()
    };
    Ok(Blocks {
        format: BlockFormat::Bc7,
        width,
        height,
        base_color: each(|t| &t.base_color, mode6),
        normal: each(|t| &t.normal, bc5),
        orm: each(|t| &t.orm, mode6),
    })
}

/// A block's sixteen texels, row by row.
type Texels = [[f32; 4]; 16];

/// One level's texels as blocks, row by row (an edge texel repeated where a level ends inside one).
fn encoded(rgba: &[u8], width: u32, height: u32, block: fn(&Texels) -> [u8; BLOCK_BYTES]) -> Vec<u8> {
    let (w, h, side) = (width as usize, height as usize, BLOCK as usize);
    let texels = rgba.as_chunks::<4>().0;
    let mut out = Vec::with_capacity(w.div_ceil(side) * h.div_ceil(side) * BLOCK_BYTES);
    for top in (0..h).step_by(side) {
        for left in (0..w).step_by(side) {
            let texels: Texels = std::array::from_fn(|i| {
                let (x, y) = ((left + i % side).min(w - 1), (top + i / side).min(h - 1));
                texels[y * w + x].map(f32::from)
            });
            out.extend(block(&texels));
        }
    }
    out
}

/// BC7's steps along a line of 16, in 64ths.
const WEIGHTS: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// A block as mode 6 holds it: its line's two ends (7 bits a channel, and one below them that an
/// end's four channels share), each texel's step along it, and how far off that leaves them (squared).
struct Line {
    ends: [[u32; 4]; 2],
    below: [u32; 2],
    steps: [usize; 16],
    off: f32,
}

impl Line {
    /// The line nearest `ends` (0..255) that mode 6 can hold, each texel at its nearest step.
    fn through(texels: &Texels, ends: [[f32; 4]; 2]) -> Line {
        let held = ends.map(|end| {
            // The shared bit that leaves the four channels nearest.
            [0u32, 1]
                .map(|bit| {
                    let q = end.map(|v| ((v - bit as f32) * 0.5).round().clamp(0.0, 127.0) as u32);
                    let off: f32 = (0..4).map(|c| ((q[c] * 2 + bit) as f32 - end[c]).powi(2)).sum();
                    (off, q, bit)
                })
                .into_iter()
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .expect("two")
        });
        let whole = held.map(|(_, q, bit)| q.map(|v| v * 2 + bit));
        let steps: [[f32; 4]; 16] =
            WEIGHTS.map(|w| std::array::from_fn(|c| (((64 - w) * whole[0][c] + w * whole[1][c] + 32) >> 6) as f32));
        let from = whole[0].map(|v| v as f32);
        let along: [f32; 4] = std::array::from_fn(|c| whole[1][c] as f32 - from[c]);
        let scale = 15.0 / dot(along, along).max(1e-6);
        let mut off = 0.0;
        let nearest = texels.map(|t| {
            let step = (dot(sub(t, from), along) * scale).round().clamp(0.0, 15.0) as usize;
            let d = sub(t, steps[step]);
            off += dot(d, d);
            step
        });
        Line { ends: held.map(|(_, q, _)| q), below: held.map(|(.., bit)| bit), steps: nearest, off }
    }

    /// The ends that leave `texels` nearest the steps they are at, by least squares: none where they
    /// are all at one.
    fn refitted(&self, texels: &Texels) -> Option<[[f32; 4]; 2]> {
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let (mut a, mut b) = ([0.0f32; 4], [0.0f32; 4]);
        for (texel, &step) in texels.iter().zip(&self.steps) {
            let w = WEIGHTS[step] as f32 / 64.0;
            let v = 1.0 - w;
            (aa, ab, bb) = (aa + v * v, ab + v * w, bb + w * w);
            for c in 0..4 {
                a[c] += v * texel[c];
                b[c] += w * texel[c];
            }
        }
        let det = aa * bb - ab * ab;
        (det > 1e-4).then(|| {
            let end = |p: f32, q: f32| -> [f32; 4] {
                std::array::from_fn(|c| ((a[c] * p + b[c] * q) / det).clamp(0.0, 255.0))
            };
            [end(bb, -ab), end(-ab, aa)]
        })
    }

    /// As the block's 16 bytes.
    fn bytes(mut self) -> [u8; BLOCK_BYTES] {
        // The first texel's step is written without its top bit: the line runs the way that has it 0.
        if self.steps[0] >= 8 {
            self.ends.swap(0, 1);
            self.below.swap(0, 1);
            self.steps = self.steps.map(|s| 15 - s);
        }
        let mut bits = 1u128 << 6;
        let mut at = 7;
        let mut put = |value: u32, wide: u32| {
            bits |= u128::from(value) << at;
            at += wide;
        };
        for c in 0..4 {
            put(self.ends[0][c], 7);
            put(self.ends[1][c], 7);
        }
        put(self.below[0], 1);
        put(self.below[1], 1);
        for (i, &step) in self.steps.iter().enumerate() {
            put(step as u32, if i == 0 { 3 } else { 4 });
        }
        bits.to_le_bytes()
    }
}

/// A block of four channels, as BC7's mode 6.
fn mode6(texels: &Texels) -> [u8; BLOCK_BYTES] {
    let mut mean = [0.0f32; 4];
    texels.iter().for_each(|t| (0..4).for_each(|c| mean[c] += t[c] / 16.0));
    let axis = spread(texels, mean);
    let (mut least, mut most) = (0.0f32, 0.0f32);
    for t in texels {
        let at = dot(sub(*t, mean), axis);
        (least, most) = (least.min(at), most.max(at));
    }
    let end = |at: f32| -> [f32; 4] { std::array::from_fn(|c| (mean[c] + axis[c] * at).clamp(0.0, 255.0)) };
    let mut best = Line::through(texels, [end(least), end(most)]);
    for _ in 0..REFITS {
        let Some(ends) = best.refitted(texels) else { break };
        let next = Line::through(texels, ends);
        if next.off >= best.off {
            break;
        }
        best = next;
    }
    best.bytes()
}

/// The unit direction `texels` are spread most along about their `mean` (zero where they are one).
fn spread(texels: &Texels, mean: [f32; 4]) -> [f32; 4] {
    let mut about = [[0.0f32; 4]; 4];
    for t in texels {
        let d = sub(*t, mean);
        for (row, by) in about.iter_mut().zip(d) {
            (0..4).for_each(|c| row[c] += by * d[c]);
        }
    }
    // The power method, from the channel that varies most.
    let first = (0..4).max_by(|&a, &b| about[a][a].total_cmp(&about[b][b])).expect("four");
    let mut axis = about[first];
    for _ in 0..4 {
        let long = dot(axis, axis).sqrt();
        if long < 1e-6 {
            return [0.0; 4];
        }
        let unit = axis.map(|v| v / long);
        axis = std::array::from_fn(|c| dot(about[c], unit));
    }
    let long = dot(axis, axis).sqrt().max(1e-6);
    axis.map(|v| v / long)
}

/// A normal's x and y, as BC5.
fn bc5(texels: &Texels) -> [u8; BLOCK_BYTES] {
    let (x, y) = (bc4(texels.map(|t| t[0])), bc4(texels.map(|t| t[1])));
    std::array::from_fn(|i| if i < 8 { x[i] } else { y[i - 8] })
}

/// One channel between two bytes, its eight steps from the higher to the lower.
fn bc4(values: [f32; 16]) -> [u8; 8] {
    let fit = |high: f32, low: f32| {
        let (high, low) = (high.round().clamp(0.0, 255.0), low.round().clamp(0.0, 255.0));
        let scale = 7.0 / (high - low).max(1.0);
        let steps = values.map(|v| ((high - v) * scale).round().clamp(0.0, 7.0));
        let off: f32 = values.iter().zip(steps).map(|(v, s)| (high + (low - high) * s / 7.0 - v).powi(2)).sum();
        (off, high, low, steps)
    };
    let (high, low) = values.iter().fold((0.0f32, 255.0f32), |(h, l), v| (h.max(*v), l.min(*v)));
    let mut best = fit(high, low);
    for _ in 0..REFITS {
        let (mut aa, mut ab, mut bb, mut a, mut b) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (value, step) in values.iter().zip(best.3) {
            let w = step / 7.0;
            let v = 1.0 - w;
            (aa, ab, bb, a, b) = (aa + v * v, ab + v * w, bb + w * w, a + v * value, b + w * value);
        }
        let det = aa * bb - ab * ab;
        if det < 1e-4 {
            break;
        }
        let next = fit((a * bb - b * ab) / det, (b * aa - a * ab) / det);
        if next.0 >= best.0 || next.1 <= next.2 {
            break;
        }
        best = next;
    }
    let (_, high, low, steps) = best;
    let mut bits = u64::from(high as u8) | u64::from(low as u8) << 8;
    // Every value one: both bytes it, and step 0 of any reading of them.
    if high > low {
        for (i, step) in steps.into_iter().enumerate() {
            // Numbered with the two ends first.
            let code = [0u64, 2, 3, 4, 5, 6, 7, 1][step as usize];
            bits |= code << (16 + i * 3);
        }
    }
    bits.to_le_bytes()
}

fn dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

fn sub(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|c| a[c] - b[c])
}
