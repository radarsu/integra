//! A model's surface maps at the sizes clients pick from (texture **tiers**: a device holds what
//! it can afford), and block-compressed ([`Blocks`]: BC7 for desktop GPUs, ASTC 4×4 for mobile
//! ones) with their whole mip chains, which the renderer cannot make for compressed maps itself.
//!
//! Every level is made by the CPU's one mip filter ([`resize`], and [`resize_map`] of a map that
//! stands alone), as the renderer makes the levels of uncompressed maps on the GPU
//! (`integra-render`'s `mipmaps.wgsl`, to within a byte: that shader says why): an area filter
//! over the level above (a 2×2 box where the size is even), colour averaged in linear light, a
//! normal as the renormalised sum of its texels' directions, occlusion, metalness and subsurface
//! as they are stored, and roughness widened by how far those normals part ([`widened`]): a bump
//! too fine for its level goes on scattering light. So a tier is the full-size maps' own mip
//! level, and a compressed chain holds the same levels as the uncompressed maps' would. A decal
//! atlas's levels are made by the same filter ([`crate::decal`]). Blocks are made by a tool
//! (`integra model pack`, with native encoders) or by the client itself ([`crate::encode`]).

use integra_math::color::{linear_to_srgb8, srgb8_to_linear};

use crate::bake::Textures;

/// A block-compressed format of a model's surface maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BlockFormat {
    /// BC7, and BC5 for the normal map: 16 bytes per 4×4 texels (`TEXTURE_COMPRESSION_BC`).
    Bc7,
    /// ASTC with 4×4 blocks: 16 bytes per 4×4 texels (`TEXTURE_COMPRESSION_ASTC`).
    Astc4x4,
}

impl BlockFormat {
    pub const ALL: [BlockFormat; 2] = [BlockFormat::Bc7, BlockFormat::Astc4x4];

    /// Its name in a manifest (`bc7`, `astc`).
    pub fn name(self) -> &'static str {
        match self {
            BlockFormat::Bc7 => "bc7",
            BlockFormat::Astc4x4 => "astc",
        }
    }

    pub fn named(name: &str) -> Option<BlockFormat> {
        BlockFormat::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Its tag in an asset.
    pub(crate) fn code(self) -> u32 {
        match self {
            BlockFormat::Bc7 => 0,
            BlockFormat::Astc4x4 => 1,
        }
    }

    pub(crate) fn of_code(code: u32) -> Option<BlockFormat> {
        BlockFormat::ALL.into_iter().find(|f| f.code() == code)
    }
}

/// Texels per block side, and bytes per block, of every [`BlockFormat`].
pub const BLOCK: u32 = 4;
pub const BLOCK_BYTES: usize = 16;

/// A model's three surface maps block-compressed (of the normal map, its x and y), each its whole mip chain (largest first,
/// down to 1×1; each level its blocks row by row, a level smaller than a block padded to one).
#[derive(Clone, Debug, PartialEq)]
pub struct Blocks {
    pub format: BlockFormat,
    pub width: u32,
    pub height: u32,
    pub base_color: Vec<Vec<u8>>,
    pub normal: Vec<Vec<u8>>,
    pub orm: Vec<Vec<u8>>,
}

impl Blocks {
    /// The bytes a level of a `width`×`height` chain takes.
    pub fn level_bytes(width: u32, height: u32, level: usize) -> usize {
        let (w, h) = level_size(width, height, level);
        (w.div_ceil(BLOCK) * h.div_ceil(BLOCK)) as usize * BLOCK_BYTES
    }

    /// Whether every map holds the same whole chain, every level the bytes its size takes.
    pub fn valid(&self) -> bool {
        let levels = levels(self.width, self.height);
        self.width > 0
            && self.height > 0
            && self.width.is_multiple_of(BLOCK)
            && self.height.is_multiple_of(BLOCK)
            && [&self.base_color, &self.normal, &self.orm].iter().all(|chain| {
                chain.len() == levels
                    && chain.iter().enumerate().all(|(l, b)| b.len() == Blocks::level_bytes(self.width, self.height, l))
            })
    }

    /// What the three chains take on the GPU.
    pub fn bytes(&self) -> u64 {
        [&self.base_color, &self.normal, &self.orm].iter().flat_map(|c| c.iter()).map(|l| l.len() as u64).sum()
    }
}

/// What three `width`×`height` RGBA8 maps take on the GPU with their whole mip chains.
pub fn rgba8_bytes(width: u32, height: u32) -> u64 {
    (0..levels(width, height)).map(|l| level_size(width, height, l)).map(|(w, h)| u64::from(w * h) * 4 * 3).sum()
}

/// How many levels a whole chain of a `width`×`height` map has.
pub fn levels(width: u32, height: u32) -> usize {
    (32 - width.max(height).max(1).leading_zeros()) as usize
}

/// The size of a chain's `level`.
pub fn level_size(width: u32, height: u32, level: usize) -> (u32, u32) {
    ((width >> level).max(1), (height >> level).max(1))
}

/// The next mip level of `maps` (each side halved, at least 1), as the renderer makes it.
pub fn halve(maps: &Textures) -> Textures {
    resize(maps, (maps.width / 2).max(1), (maps.height / 2).max(1))
}

/// `maps` filtered down to `width`×`height` (no larger than they are) as [`halve`] filters: each
/// texel the area-weighted average of what it covers ([`resize_map`]), its roughness [`widened`] by
/// how far the normals it covers part. Maps are addressed by normalised UVs, so any size draws the
/// same surface.
pub fn resize(maps: &Textures, width: u32, height: u32) -> Textures {
    let from = (maps.width, maps.height);
    let to = (width.clamp(1, maps.width), height.clamp(1, maps.height));
    let (mut normal, mut orm) = (Vec::new(), Vec::new());
    // How far the normals under each texel agree: 1 where they are one, 0 where they cancel. (Of
    // their own lengths, which a byte's rounding leaves a little off 1.)
    let mut agree = Vec::new();
    area_filter(
        from,
        to,
        |i| {
            let texel = &maps.normal[i * 4..][..4];
            let n = direction(texel);
            [n[0], n[1], n[2], f64::from(texel[3]), length(n)]
        },
        |[x, y, z, a, lengths], weight| {
            normal.extend(encoded([x, y, z]));
            normal.push((a / weight).round() as u8);
            agree.push(length([x, y, z]) / lengths.max(1e-6));
        },
    );
    let mut agree = agree.into_iter();
    area_filter(
        from,
        to,
        |i| std::array::from_fn(|c| f64::from(maps.orm[i * 4 + c])),
        |sum: [f64; 4], weight| {
            let [occlusion, roughness, metalness, subsurface] = sum.map(|s| s / weight);
            let roughness = widened(roughness / 255.0, agree.next().expect("a texel of each map")) * 255.0;
            orm.extend([occlusion, roughness, metalness, subsurface].map(|v| v.round() as u8));
        },
    );
    Textures {
        width: to.0,
        height: to.1,
        base_color: resize_map(&maps.base_color, from, to, Texels::Color),
        normal,
        orm,
    }
}

/// The roughness of a texel that stands for several of mean roughness `roughness` whose normals'
/// mean is `agree` long (0..1).
///
/// The mean of unit normals falls short of 1 as they part: they are taken for a von Mises-Fisher
/// lobe of concentration κ = (3a − a³) / (1 − a²) (Banerjee et al. 2005, as in Toksvig's and
/// Olano & Baker's filtering), whose spread is a rough surface's slope variance, and variances
/// add: α² gains [`PARTED`] / κ. Level by level, each on the one above, they add up to the whole
/// chain's.
pub fn widened(roughness: f64, agree: f64) -> f64 {
    let a = agree.min(1.0);
    let parted = PARTED * (1.0 - a * a) / (a * (3.0 - a * a));
    let square = roughness * roughness;
    (square * square + parted).min(1.0).sqrt().sqrt()
}

/// What a lobe of normals of concentration 1 adds to a surface's α² (`mipmaps.wgsl` has the same).
/// Beckmann's α² is twice the slopes' variance on an axis, 1 / κ here, which would make it 2; the
/// GGX lobe the renderer shades with is longer in the tail than the normals' own, and is nearest
/// the mean of what the texels themselves reflect at this (`bench/optimizations/polish-geometry.md`).
const PARTED: f64 = 1.0;

/// The direction a texel encodes, not normalised: each byte centred on 127.5, so opposing normals
/// cancel without inventing one.
fn direction(texel: &[u8]) -> [f64; 3] {
    std::array::from_fn(|c| f64::from(texel[c]) * 2.0 - 255.0)
}

fn length(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// A sum of directions, renormalised, as a normal map's bytes.
fn encoded(sum: [f64; 3]) -> [u8; 3] {
    let length = length(sum).max(1e-6);
    sum.map(|v| ((v / length * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// What an RGBA8 map's texels hold, which says how [`resize_map`] averages them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Texels {
    /// sRGB colour and linear alpha (`*UnormSrgb` on the GPU): the colour averaged in linear
    /// light, so a colour premultiplied in linear light (a decal atlas) stays premultiplied.
    Color,
    /// A direction encoded `n * 0.5 + 0.5`, and a linear alpha: the directions summed (each
    /// byte centred on 127.5, so opposing normals cancel without inventing one) and renormalised.
    Normal,
    /// Values as stored (occlusion, roughness, metalness, subsurface), averaged.
    Linear,
}

/// One RGBA8 map of `from` (width, height) filtered down to `to` (each side at least 1, no
/// larger than it is): each texel the area-weighted average of the texels it covers, odd sizes
/// included (a texel straddling two is shared by the area of each it covers), as `texels` says.
/// The CPU's one mip filter: every level a renderer is not left to make itself (block-compressed
/// tiers, a decal atlas) is made by it.
pub fn resize_map(rgba: &[u8], from: (u32, u32), to: (u32, u32), texels: Texels) -> Vec<u8> {
    let mut out = Vec::with_capacity(to.0.max(1) as usize * to.1.max(1) as usize * 4);
    area_filter(
        from,
        to,
        |i| {
            let texel = &rgba[i * 4..][..4];
            let [r, g, b] = match texels {
                Texels::Color => std::array::from_fn(|c| f64::from(srgb8_to_linear(texel[c]))),
                Texels::Normal => direction(texel),
                Texels::Linear => std::array::from_fn(|c| f64::from(texel[c])),
            };
            [r, g, b, f64::from(texel[3])]
        },
        |[r, g, b, a], weight| {
            out.extend(match texels {
                Texels::Color => [r, g, b].map(|v| linear_to_srgb8((v / weight) as f32)),
                Texels::Normal => encoded([r, g, b]),
                Texels::Linear => [r, g, b].map(|v| (v / weight).round() as u8),
            });
            out.push((a / weight).round() as u8);
        },
    );
    out
}

/// For each texel of a map of `to`, row by row, over those of a map of `from` it covers: `put` with
/// the sum of their `value`s (by their index), each by the area of it covered, and all that area.
fn area_filter<const N: usize>(
    from: (u32, u32),
    to: (u32, u32),
    value: impl Fn(usize) -> [f64; N],
    mut put: impl FnMut([f64; N], f64),
) {
    let (sw, sh) = (from.0 as usize, from.1 as usize);
    let (dw, dh) = ((to.0 as usize).clamp(1, sw), (to.1 as usize).clamp(1, sh));
    for y in 0..dh {
        // The source rows this one covers, each with its share of it (in units of `dh`).
        let (lo_y, hi_y) = (y * sh, (y + 1) * sh);
        for x in 0..dw {
            let (lo_x, hi_x) = (x * sw, (x + 1) * sw);
            let (mut sum, mut weight) = ([0f64; N], 0f64);
            for sy in lo_y / dh..hi_y.div_ceil(dh) {
                let wy = (hi_y.min((sy + 1) * dh) - lo_y.max(sy * dh)) as f64;
                for sx in lo_x / dw..hi_x.div_ceil(dw) {
                    let wx = (hi_x.min((sx + 1) * dw) - lo_x.max(sx * dw)) as f64;
                    let w = wx * wy;
                    for (s, v) in sum.iter_mut().zip(value(sy * sw + sx)) {
                        *s += v * w;
                    }
                    weight += w;
                }
            }
            put(sum, weight);
        }
    }
}

/// The whole mip chain of one RGBA8 `width`×`height` map ([`resize_map`] level by level),
/// `level0` first, down to 1×1.
pub fn map_chain(level0: Vec<u8>, width: u32, height: u32, texels: Texels) -> Vec<Vec<u8>> {
    let mut levels = vec![level0];
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let next = ((w / 2).max(1), (h / 2).max(1));
        levels.push(resize_map(levels.last().expect("level 0"), (w, h), next, texels));
        (w, h) = next;
    }
    levels
}

/// `maps` halved until their longer side is at most `size` (as they are if it already is), then
/// trimmed to whole blocks (each side down to a multiple of [`BLOCK`], [`resize`]d) so a
/// block-compressed chain can start from them.
pub fn at_most(maps: &Textures, size: u32) -> Textures {
    let mut maps = maps.clone();
    while maps.width.max(maps.height) > size && maps.width.max(maps.height) > 1 {
        maps = halve(&maps);
    }
    let whole = |side: u32| (side / BLOCK * BLOCK).max(BLOCK.min(side));
    if (whole(maps.width), whole(maps.height)) != (maps.width, maps.height) {
        maps = resize(&maps, whole(maps.width), whole(maps.height));
    }
    maps
}

/// The whole mip chain of `maps`, `maps` first.
pub fn chain(maps: Textures) -> Vec<Textures> {
    let mut levels = vec![maps];
    while let Some(last) = levels.last().filter(|l| l.width > 1 || l.height > 1) {
        let next = halve(last);
        levels.push(next);
    }
    levels
}

/// How finely a model wears its surface maps: of its textured triangles (`indices` into
/// `vertices`, those flagged [`crate::bake::TEXTURED`]), each wears √(its UV area / its surface
/// area) of the maps' UV units along a metre, and this is the least of those worn by all but the
/// coarsest `coarse` share of its textured surface (by area; 0: the coarsest triangle of all), to
/// within a sixteenth of a doubling. A map `w` texels wide lays `w ×` this texels along a metre of
/// the surface: what a renderer weighs against the pixels a metre of it covers on screen to know
/// which level it samples. None without a textured triangle of any area. One pass over the
/// triangles, nothing allocated.
pub fn uv_per_metre(vertices: &[crate::bake::Vertex], indices: &[u32], coarse: f32) -> Option<f32> {
    // Areas by log2 of what each wears, in steps of an eighth of a doubling from 2^-LOWEST.
    const STEPS: usize = 8;
    const LOWEST: f32 = 16.0;
    let mut areas = [0.0f32; 2 * LOWEST as usize * STEPS];
    let textured = |v: &crate::bake::Vertex| v.material & crate::bake::TEXTURED != 0;
    for t in indices.as_chunks::<3>().0 {
        let [Some(a), Some(b), Some(c)] = t.map(|i| vertices.get(i as usize)) else { continue };
        if !(textured(a) && textured(b) && textured(c)) {
            continue;
        }
        let edge = |p: [f32; 3], q: [f32; 3]| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let (e1, e2) = (edge(a.position, b.position), edge(a.position, c.position));
        let cross = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let surface = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        let (u1, u2) = ([b.uv[0] - a.uv[0], b.uv[1] - a.uv[1]], [c.uv[0] - a.uv[0], c.uv[1] - a.uv[1]]);
        let picture = (u1[0] * u2[1] - u1[1] * u2[0]).abs();
        if surface > 1e-12 && picture > 0.0 {
            let step = ((0.5 * (picture / surface).log2() + LOWEST) * STEPS as f32).floor();
            areas[(step.max(0.0) as usize).min(areas.len() - 1)] += surface;
        }
    }
    let total: f32 = areas.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let past = total * coarse.clamp(0.0, 1.0);
    let mut covered = 0.0;
    let step = areas.iter().position(|&area| {
        covered += area;
        area > 0.0 && covered > past
    })?;
    Some(((step as f32 + 0.5) / STEPS as f32 - LOWEST).exp2())
}

/// One level's texels padded (edge texels repeated) to whole blocks, for an encoder.
pub fn padded(rgba: &[u8], width: u32, height: u32) -> (Vec<u8>, u32, u32) {
    let (pw, ph) = (width.div_ceil(BLOCK) * BLOCK, height.div_ceil(BLOCK) * BLOCK);
    if (pw, ph) == (width, height) {
        return (rgba.to_vec(), width, height);
    }
    let mut out = Vec::with_capacity((pw * ph * 4) as usize);
    for y in 0..ph {
        let sy = y.min(height - 1);
        for x in 0..pw {
            let at = ((sy * width + x.min(width - 1)) * 4) as usize;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    (out, pw, ph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(width: u32, height: u32, color: [u8; 4], normal: [u8; 4], orm: [u8; 4]) -> Textures {
        let n = (width * height) as usize;
        Textures { width, height, base_color: color.repeat(n), normal: normal.repeat(n), orm: orm.repeat(n) }
    }

    #[test]
    fn a_chain_runs_to_one_texel_at_the_renderers_sizes() {
        let levels = chain(flat(12, 5, [200, 100, 50, 255], [128, 128, 255, 0], [255, 128, 0, 10]));
        let sizes: Vec<(u32, u32)> = levels.iter().map(|l| (l.width, l.height)).collect();
        assert_eq!(sizes, [(12, 5), (6, 2), (3, 1), (1, 1)]);
        assert_eq!(levels.len(), super::levels(12, 5));
        for l in &levels {
            assert_eq!(&l.base_color[..4], &[200, 100, 50, 255], "a flat colour stays itself");
            assert_eq!(&l.orm[..4], &[255, 128, 0, 10]);
        }
    }

    #[test]
    fn colour_averages_in_linear_light_and_normals_renormalise() {
        let mut maps = flat(2, 1, [0, 0, 0, 255], [255, 128, 128, 0], [0; 4]);
        maps.base_color[4..8].copy_from_slice(&[255, 255, 255, 255]);
        maps.normal[4..8].copy_from_slice(&[128, 255, 128, 0]);
        let half = halve(&maps);
        assert_eq!(half.base_color[0], 188, "half of white in linear light, sRGB-encoded");
        let n: Vec<f64> = half.normal[..3].iter().map(|&c| f64::from(c) / 255.0 * 2.0 - 1.0).collect();
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!((length - 1.0).abs() < 0.02, "unit length: {n:?}");
        assert!((n[0] - n[1]).abs() < 0.01, "between the two: {n:?}");
    }

    /// A bump too fine for a level roughens it: by nothing where the normals are one, however
    /// their bytes round; by their spread where they part, as much whichever way the levels go
    /// there; wholly where they cancel.
    #[test]
    fn normals_that_part_widen_the_roughness_of_the_level_above_them() {
        let encode = |n: [f64; 3]| n.map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8);
        // Ripples of 0.2 rad either way along x, on a surface leaning along y.
        let rippled = |angle: f64| {
            let mut maps = flat(8, 8, [9; 4], [0; 4], [255, 77, 0, 10]);
            for (i, n) in maps.normal.chunks_exact_mut(4).enumerate() {
                let a = if i % 2 == 0 { angle } else { -angle };
                n[..3].copy_from_slice(&encode([a.sin(), 0.6 * a.cos(), 0.8 * a.cos()]));
            }
            maps
        };
        for level in &chain(rippled(0.0))[1..] {
            assert_eq!(&level.orm[..4], &[255, 77, 0, 10], "normals that are one leave it as it is");
        }
        let levels = chain(rippled(0.2));
        let want = widened(77.0 / 255.0, 0.2f64.cos());
        assert!(want > 0.4, "{want}");
        for level in &levels[1..] {
            let got = f64::from(level.orm[1]) / 255.0;
            assert!((got - want).abs() < 0.006, "{got}, not {want}, at {}×{}", level.width, level.height);
        }
        assert_eq!((levels[1].orm[0], levels[1].orm[3]), (255, 10));
        assert_eq!(resize(&rippled(0.2), 1, 1).orm, levels[3].orm, "at one go or level by level");
        assert_eq!(widened(0.3, 0.0), 1.0, "normals that cancel");
    }

    #[test]
    fn a_tier_is_the_full_maps_own_level() {
        let mut maps = flat(16, 8, [10, 20, 30, 255], [128, 128, 255, 0], [1, 2, 3, 4]);
        maps.base_color.iter_mut().enumerate().for_each(|(i, c)| *c = (i * 7 % 251) as u8);
        assert_eq!(at_most(&maps, 4), chain(maps.clone())[2]);
        assert_eq!(at_most(&maps, 64), maps);
        let mut tall = flat(16, 12, [10, 20, 30, 255], [128, 128, 255, 0], [1, 2, 3, 4]);
        tall.orm.iter_mut().enumerate().for_each(|(i, c)| *c = (i * 13 % 251) as u8);
        let tier = at_most(&tall, 8);
        assert_eq!((tier.width, tier.height), (8, 4), "8×6 trimmed to whole blocks");
    }

    #[test]
    fn an_odd_side_keeps_its_last_texels_by_the_share_each_covers() {
        // 5×1 to 2×1: each output texel covers two and a half source texels.
        let row: Vec<u8> = [0u8, 0, 0, 0, 200].iter().flat_map(|&v| [v, v, v, v]).collect();
        let half = resize_map(&row, (5, 1), (2, 1), Texels::Linear);
        assert_eq!(&half[..4], &[0; 4]);
        assert_eq!(&half[4..], &[80; 4], "the last column is half a texel of 2.5: (0 * 1.5 + 200) / 2.5");
        let chain = map_chain(row, 5, 1, Texels::Linear);
        assert_eq!(chain.iter().map(Vec::len).collect::<Vec<_>>(), [20, 8, 4]);
        assert_eq!(&chain[2][..], &[40; 4], "the whole row's mean");
    }

    #[test]
    fn bytes_of_a_whole_chain() {
        assert_eq!(rgba8_bytes(4, 4), (16 + 4 + 1) * 12);
        assert_eq!(Blocks::level_bytes(8, 8, 0), 4 * 16);
        assert_eq!(Blocks::level_bytes(8, 8, 2), 16, "a 2×2 level is one block");
    }

    #[test]
    fn how_finely_a_model_wears_its_maps_leaves_out_its_coarsest_share() {
        use crate::bake::{TEXTURED, Vertex};
        // Two unit squares (a metre a side): one wears a tenth of the maps' width along a metre,
        // the other, three times its area, a hundredth; and an untextured one, ignored.
        let square = |x: f32, side: f32, uv: f32, material: u32| -> [Vertex; 4] {
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[u, v]| Vertex {
                position: [x + u * side, v * side, 0.0],
                uv: [u * uv, v * uv],
                material,
                ..Vertex::default()
            })
        };
        let mut vertices = Vec::new();
        vertices.extend(square(0.0, 1.0, 0.1, TEXTURED));
        vertices.extend(square(2.0, 3f32.sqrt(), 0.01 * 3f32.sqrt(), TEXTURED));
        vertices.extend(square(5.0, 1.0, 1.0, 0));
        let indices: Vec<u32> = (0..3).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i)).collect();
        let at = |coarse: f32| uv_per_metre(&vertices, &indices, coarse).unwrap();
        // To within a sixteenth of a doubling.
        let near = |got: f32, want: f32| (got / want).log2().abs() <= 1.0 / 16.0;
        assert!(near(at(0.0), 0.01), "the coarsest: {}", at(0.0));
        assert!(near(at(0.5), 0.01), "half the area is still the coarse square's: {}", at(0.5));
        assert!(near(at(0.8), 0.1), "past its three quarters, the fine one's: {}", at(0.8));
        assert_eq!(uv_per_metre(&vertices[8..], &[0, 1, 2], 0.0), None, "nothing textured");
    }
}
