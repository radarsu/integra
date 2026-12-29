//! Block-compressing a model's surface maps on the device that draws it ([`compress`]), without a
//! native encoder: a browser's worker, once it has decoded an asset's RGBA8 maps. Those are JPEG and
//! PNG on the way, a half to an eighth of what the same maps weigh as blocks, and uncompressed on the
//! GPU four times what blocks take: packed so and compressed on arrival, a model is small in both, on
//! a desktop's GPU (BC7 and BC5: `bc`) and on a phone's (ASTC 4×4: `astc`) alike.
//!
//! Colour and occlusion-roughness-metalness go as one line through a block's channels, a normal's x
//! and y each on a line of its own (in ASTC, on one where that is nearer). A pack's encoder
//! (`integra-assets`' `blocks`, native) tries every way a format has of saying a block instead: it
//! keeps a block of two unlike colours better, at several times the work. Every line is fitted the
//! same way ([`Line::fitted`]): through its texels' spread, each texel to its nearest step, the ends
//! then moved to where they serve those steps best (least squares), kept if that is nearer. What a
//! format adds is where along a line its steps are, which ends it can say, and how it writes them.

mod astc;
mod bc;

use crate::bake::Textures;
use crate::tiers::{self, BLOCK, BLOCK_BYTES, BlockFormat, Blocks};

/// How many times a line's ends are moved to serve its texels' steps better.
const REFITS: usize = 2;

/// `maps` and their whole mip chain ([`tiers::chain`]) as `format`; given back where they are not
/// whole blocks (a pack's always are, [`tiers::at_most`]).
pub fn compress(maps: Textures, format: BlockFormat) -> Result<Blocks, Textures> {
    let (width, height) = (maps.width, maps.height);
    if !width.is_multiple_of(BLOCK) || !height.is_multiple_of(BLOCK) {
        return Err(maps);
    }
    let levels = tiers::chain(maps);
    let each = |map: fn(&Textures) -> &[u8], block: Encoder| -> Vec<Vec<u8>> {
        levels.iter().map(|level| encoded(map(level), level.width, level.height, block)).collect()
    };
    let (channels, normal): (Encoder, Encoder) = match format {
        BlockFormat::Bc7 => (bc::mode6, bc::bc5),
        BlockFormat::Astc4x4 => (astc::channels, astc::normal),
    };
    Ok(Blocks {
        format,
        width,
        height,
        base_color: each(|t| &t.base_color, channels),
        normal: each(|t| &t.normal, normal),
        orm: each(|t| &t.orm, channels),
    })
}

/// Makes a block of its texels.
type Encoder = fn(&Texels<4>) -> [u8; BLOCK_BYTES];

/// A block's sixteen texels, row by row, `C` channels of each.
type Texels<const C: usize> = [[f32; C]; 16];

/// One level's texels as blocks, row by row (an edge texel repeated where a level ends inside one).
fn encoded(rgba: &[u8], width: u32, height: u32, block: Encoder) -> Vec<u8> {
    let (w, h, side) = (width as usize, height as usize, BLOCK as usize);
    let texels = rgba.as_chunks::<4>().0;
    let mut out = Vec::with_capacity(w.div_ceil(side) * h.div_ceil(side) * BLOCK_BYTES);
    for top in (0..h).step_by(side) {
        for left in (0..w).step_by(side) {
            let texels: Texels<4> = std::array::from_fn(|i| {
                let (x, y) = ((left + i % side).min(w - 1), (top + i / side).min(h - 1));
                texels[y * w + x].map(f32::from)
            });
            out.extend(block(&texels));
        }
    }
    out
}

/// A block's texels along one line: its two ends, as the bytes a GPU reads them as; how many steps
/// from the first towards the second each texel is; and how far off that leaves them (squared).
struct Line<const C: usize> {
    ends: [[u8; C]; 2],
    steps: [u8; 16],
    off: f32,
}

impl<const C: usize> Line<C> {
    /// A line near `texels` as a format holds it: `N` steps along it, each `weights` of the way (the
    /// first none, the last all), between ends as `held` has them (the nearest it can say to one).
    #[inline(always)]
    fn fitted<const N: usize>(texels: &Texels<C>, weights: &[f32; N], held: impl Fn([f32; C]) -> [u8; C]) -> Line<C> {
        let mut mean = [0.0f32; C];
        texels.iter().for_each(|t| (0..C).for_each(|c| mean[c] += t[c] / 16.0));
        let axis = spread(texels, mean);
        let (mut least, mut most) = (0.0f32, 0.0f32);
        for t in texels {
            let at = dot(sub(*t, mean), axis);
            (least, most) = (least.min(at), most.max(at));
        }
        let end = |at: f32| -> [f32; C] { std::array::from_fn(|c| (mean[c] + axis[c] * at).clamp(0.0, 255.0)) };
        let mut best = Line::through(texels, weights, [held(end(least)), held(end(most))]);
        for _ in 0..REFITS {
            let Some(ends) = best.refitted(texels, weights) else { break };
            let next = Line::through(texels, weights, ends.map(&held));
            if next.off >= best.off {
                break;
            }
            best = next;
        }
        best
    }

    /// Each texel at its nearest step between `ends`.
    #[inline(always)]
    fn through<const N: usize>(texels: &Texels<C>, weights: &[f32; N], ends: [[u8; C]; 2]) -> Line<C> {
        let [from, to] = ends.map(|end| end.map(f32::from));
        let along = sub(to, from);
        let last = (N - 1) as f32;
        let scale = last / dot(along, along).max(1e-6);
        let mut off = 0.0;
        let steps = texels.map(|t| {
            let step = (dot(sub(t, from), along) * scale + 0.5).clamp(0.0, last) as u8;
            let w = weights[usize::from(step)];
            let d: [f32; C] = std::array::from_fn(|c| from[c] + along[c] * w - t[c]);
            off += dot(d, d);
            step
        });
        Line { ends, steps, off }
    }

    /// The ends that leave `texels` nearest the steps they are at, by least squares: none where they
    /// are all at one.
    #[inline(always)]
    fn refitted<const N: usize>(&self, texels: &Texels<C>, weights: &[f32; N]) -> Option<[[f32; C]; 2]> {
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let (mut a, mut b) = ([0.0f32; C], [0.0f32; C]);
        for (texel, &step) in texels.iter().zip(&self.steps) {
            let w = weights[usize::from(step)];
            let v = 1.0 - w;
            (aa, ab, bb) = (aa + v * v, ab + v * w, bb + w * w);
            for c in 0..C {
                a[c] += v * texel[c];
                b[c] += w * texel[c];
            }
        }
        let det = aa * bb - ab * ab;
        (det > 1e-4).then(|| {
            let end = |p: f32, q: f32| -> [f32; C] {
                std::array::from_fn(|c| ((a[c] * p + b[c] * q) / det).clamp(0.0, 255.0))
            };
            [end(bb, -ab), end(-ab, aa)]
        })
    }

    /// The same line of `N` steps from its other end.
    fn turned<const N: usize>(self) -> Line<C> {
        let [from, to] = self.ends;
        Line { ends: [to, from], steps: self.steps.map(|s| (N - 1) as u8 - s), off: self.off }
    }
}

/// The unit direction `texels` are spread most along about their `mean` (zero where they are one).
#[inline(always)]
fn spread<const C: usize>(texels: &Texels<C>, mean: [f32; C]) -> [f32; C] {
    let mut about = [[0.0f32; C]; C];
    for t in texels {
        let d = sub(*t, mean);
        for (row, by) in about.iter_mut().zip(d) {
            (0..C).for_each(|c| row[c] += by * d[c]);
        }
    }
    // The power method, from the channel that varies most.
    let first = (0..C).max_by(|&a, &b| about[a][a].total_cmp(&about[b][b])).expect("a channel");
    let mut axis = about[first];
    for _ in 0..4 {
        let long = dot(axis, axis).sqrt();
        if long < 1e-6 {
            return [0.0; C];
        }
        let unit = axis.map(|v| v / long);
        axis = std::array::from_fn(|c| dot(about[c], unit));
    }
    let long = dot(axis, axis).sqrt().max(1e-6);
    axis.map(|v| v / long)
}

/// A block being written, from its lowest bit up.
#[derive(Default)]
struct Bits {
    bits: u128,
    /// Bits written so far.
    at: u32,
}

impl Bits {
    #[inline(always)]
    fn put(&mut self, value: u32, wide: u32) {
        self.bits |= u128::from(value) << self.at;
        self.at += wide;
    }
}

#[inline(always)]
fn dot<const C: usize>(a: [f32; C], b: [f32; C]) -> f32 {
    let mut sum = a[0] * b[0];
    (1..C).for_each(|c| sum += a[c] * b[c]);
    sum
}

#[inline(always)]
fn sub<const C: usize>(a: [f32; C], b: [f32; C]) -> [f32; C] {
    std::array::from_fn(|c| a[c] - b[c])
}

/// Steps along a line as formats define them, in 64ths of it.
const fn sixty_fourths<const N: usize>(steps: [u8; N]) -> [f32; N] {
    let mut out = [0.0; N];
    let mut i = 0;
    while i < N {
        out[i] = steps[i] as f32 / 64.0;
        i += 1;
    }
    out
}
