//! Block-compressing a model's surface maps (`integra_model::tiers::Blocks`) with native
//! encoders: BC7 and BC5 with Intel's ISPC texture compressor (`intel_tex_2`), ASTC 4×4 with Arm's
//! astcenc (`ctt-astcenc`). Each level is split into strips of block rows encoded on as many
//! threads as the machine offers (blocks are independent, so the strips' blocks are the level's).
//!
//! A normal map goes as its x and y alone, the shader taking z from their length (`common.wgsl`'s
//! `mapped_normal`). In the BC family that is BC5, which gives each of the two a line of its own
//! through every block: told to keep all three as a colour, BC7 draws one line through a block's
//! directions, which turns fine relief into 4×4 facets under a highlight (half as far off again:
//! this module's test). ASTC, its other two channels constant, keeps them as well as it did three.
//!
//! A client compresses the RGBA8 maps it is sent itself, in either format (`integra_model::encode`, in
//! Rust: of real props' maps within 4 dB of these encoders, and their normals within a quarter of a
//! degree, in BC5 the same).
//!
//! Decoding (for checking what a format loses: [`lost`]) uses astcenc for ASTC and
//! `texture2ddecoder` for the BC formats.

use integra_model::bake::Textures;
use integra_model::tiers::{self, BLOCK, BLOCK_BYTES, BlockFormat, Blocks};

/// What a map holds, which an encoder weighs differently.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Map {
    /// sRGB colour with coverage in alpha.
    Color,
    /// A tangent-space normal: its x and y in red and green, as they are.
    Normal,
    /// Linear data (occlusion/roughness/metalness/subsurface).
    Linear,
}

/// `maps` and their whole mip chain (`tiers::chain`), block-compressed in `format`.
pub fn compress(maps: &Textures, format: BlockFormat) -> Result<Blocks, String> {
    if !maps.width.is_multiple_of(BLOCK) || !maps.height.is_multiple_of(BLOCK) {
        return Err(format!("{}×{} maps are not whole {BLOCK}×{BLOCK} blocks", maps.width, maps.height));
    }
    let levels = tiers::chain(maps.clone());
    let mut blocks = Blocks {
        format,
        width: maps.width,
        height: maps.height,
        base_color: Vec::new(),
        normal: Vec::new(),
        orm: Vec::new(),
    };
    for level in &levels {
        blocks.base_color.push(encode(&level.base_color, level.width, level.height, format, Map::Color)?);
        blocks.normal.push(encode(&level.normal, level.width, level.height, format, Map::Normal)?);
        blocks.orm.push(encode(&level.orm, level.width, level.height, format, Map::Linear)?);
    }
    Ok(blocks)
}

/// One level's RGBA8 texels as blocks (padded to whole blocks).
fn encode(rgba: &[u8], width: u32, height: u32, format: BlockFormat, map: Map) -> Result<Vec<u8>, String> {
    let (texels, width, height) = tiers::padded(rgba, width, height);
    let rows = (height / BLOCK) as usize;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16).min(rows);
    let per = rows.div_ceil(threads);
    let row_bytes = (width * BLOCK * 4) as usize;
    let strips: Vec<&[u8]> = texels.chunks(per * row_bytes).collect();
    let encoded: Vec<Result<Vec<u8>, String>> = std::thread::scope(|scope| {
        let jobs: Vec<_> = strips
            .iter()
            .map(|strip| {
                let strip_height = (strip.len() / (width as usize * 4)) as u32;
                scope.spawn(move || match format {
                    BlockFormat::Bc7 if map == Map::Normal => Ok(bc5(strip, width, strip_height)),
                    BlockFormat::Bc7 => Ok(bc7(strip, width, strip_height)),
                    BlockFormat::Astc4x4 => astc(strip, width, strip_height, map),
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().map_err(|_| "an encoder panicked".to_string())?).collect()
    });
    let mut out = Vec::with_capacity((width / BLOCK * height / BLOCK) as usize * BLOCK_BYTES);
    for strip in encoded {
        out.extend_from_slice(&strip?);
    }
    Ok(out)
}

fn bc7(texels: &[u8], width: u32, height: u32) -> Vec<u8> {
    let surface = intel_tex_2::RgbaSurface { data: texels, width, height, stride: width * 4 };
    intel_tex_2::bc7::compress_blocks(&intel_tex_2::bc7::alpha_basic_settings(), &surface)
}

/// The first two channels, each its own eight levels between two bytes in every block.
fn bc5(texels: &[u8], width: u32, height: u32) -> Vec<u8> {
    let data: Vec<u8> = texels.as_chunks::<4>().0.iter().flat_map(|t| [t[0], t[1]]).collect();
    intel_tex_2::bc5::compress_blocks(&intel_tex_2::RgSurface { data: &data, width, height, stride: width * 2 })
}

fn astc(texels: &[u8], width: u32, height: u32, map: Map) -> Result<Vec<u8>, String> {
    use ctt_astcenc::{Context, Flags, Preset, Profile, Swizzle, SwizzleChannel, bindings};
    let profile = if map == Map::Color { Profile::LdrSrgb } else { Profile::Ldr };
    let swizzle = match map {
        Map::Normal => Swizzle { b: SwizzleChannel::Zero, a: SwizzleChannel::One, ..Swizzle::IDENTITY },
        Map::Color | Map::Linear => Swizzle::IDENTITY,
    };
    let config = ctt_astcenc::config_init(profile, BLOCK, BLOCK, 1, Preset::Medium, Flags::USE_DECODE_UNORM8)
        .map_err(|e| format!("astcenc: {e}"))?;
    let mut context = Context::new(&config).map_err(|e| format!("astcenc: {e}"))?;
    let mut data = texels.to_vec();
    let mut plane = data.as_mut_ptr().cast::<std::ffi::c_void>();
    let mut image = bindings::astcenc_image {
        dim_x: width,
        dim_y: height,
        dim_z: 1,
        data_type: bindings::astcenc_type_ASTCENC_TYPE_U8,
        data: &mut plane,
    };
    let mut out = vec![0u8; (width / BLOCK * height / BLOCK) as usize * BLOCK_BYTES];
    context.compress(&mut image, swizzle, &mut out).map_err(|e| format!("astcenc: {e}"))?;
    Ok(out)
}

/// Blocks' top level decoded back to RGBA8 (what a GPU samples there, a normal's z made of its x and
/// y as the shader makes it), each map.
pub fn decode(blocks: &Blocks) -> Result<Textures, String> {
    let (w, h) = (blocks.width, blocks.height);
    let map = |level: &[u8], map: Map| -> Result<Vec<u8>, String> {
        match blocks.format {
            BlockFormat::Bc7 => {
                let mut pixels = vec![0u32; (w * h) as usize];
                let decode =
                    if map == Map::Normal { texture2ddecoder::decode_bc5 } else { texture2ddecoder::decode_bc7 };
                decode(level, w as usize, h as usize, &mut pixels)?;
                // BGRA in each u32's bytes, little-endian: B, G, R, A.
                Ok(pixels
                    .iter()
                    .flat_map(|p| {
                        let [b, g, r, a] = p.to_le_bytes();
                        [r, g, b, a]
                    })
                    .collect())
            }
            BlockFormat::Astc4x4 => {
                use ctt_astcenc::{Context, Flags, Preset, Profile, Swizzle, bindings};
                let profile = if map == Map::Color { Profile::LdrSrgb } else { Profile::Ldr };
                let config = ctt_astcenc::config_init(profile, BLOCK, BLOCK, 1, Preset::Fast, Flags::DECOMPRESS_ONLY)
                    .map_err(|e| format!("astcenc: {e}"))?;
                let mut context = Context::new(&config).map_err(|e| format!("astcenc: {e}"))?;
                let mut out = vec![0u8; (w * h * 4) as usize];
                let mut plane = out.as_mut_ptr().cast::<std::ffi::c_void>();
                let mut image = bindings::astcenc_image {
                    dim_x: w,
                    dim_y: h,
                    dim_z: 1,
                    data_type: bindings::astcenc_type_ASTCENC_TYPE_U8,
                    data: &mut plane,
                };
                context.decompress(level, &mut image, Swizzle::IDENTITY).map_err(|e| format!("astcenc: {e}"))?;
                Ok(out)
            }
        }
    };
    let mut normal = map(&blocks.normal[0], Map::Normal)?;
    for texel in normal.as_chunks_mut::<4>().0 {
        let [x, y] = [texel[0], texel[1]].map(|c| f32::from(c) / 127.5 - 1.0);
        texel[2] = (((1.0 - x * x - y * y).max(0.0).sqrt() + 1.0) * 127.5).round() as u8;
        texel[3] = 255;
    }
    Ok(Textures {
        width: w,
        height: h,
        base_color: map(&blocks.base_color[0], Map::Color)?,
        normal,
        orm: map(&blocks.orm[0], Map::Linear)?,
    })
}

/// What `blocks` lose of the `maps` they were made from, at the size those are.
#[derive(Clone, Copy, Debug)]
pub struct Lost {
    /// Peak signal to noise of the colour's three channels, and of occlusion, roughness and
    /// metalness together, in decibels.
    pub color: f64,
    pub orm: f64,
    /// How far the normals turn, in degrees: on average, and what all but one in a hundred stay
    /// within.
    pub normal: f64,
    pub normal_most: f64,
}

impl Lost {
    /// As a pack's report has it, to a hundredth.
    pub fn report(&self) -> serde_json::Value {
        let to = |v: f64| (v * 100.0).round() / 100.0;
        serde_json::json!({
            "color_db": to(self.color),
            "orm_db": to(self.orm),
            "normal_degrees": to(self.normal),
            "normal_degrees_most": to(self.normal_most),
        })
    }
}

/// How far `blocks` are from `maps`.
pub fn lost(maps: &Textures, blocks: &Blocks) -> Result<Lost, String> {
    let got = decode(blocks)?;
    let decibels = |a: &[u8], b: &[u8]| {
        let square =
            |(a, b): (&[u8; 4], &[u8; 4])| (0..3).map(|c| (f64::from(a[c]) - f64::from(b[c])).powi(2)).sum::<f64>();
        let sum: f64 = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).map(square).sum();
        10.0 * (255.0 * 255.0 * (a.len() / 4 * 3) as f64 / sum.max(1.0)).log10()
    };
    let mut turned = turned(&maps.normal, &got.normal);
    turned.sort_unstable_by(f64::total_cmp);
    Ok(Lost {
        color: decibels(&maps.base_color, &got.base_color),
        orm: decibels(&maps.orm, &got.orm),
        normal: turned.iter().sum::<f64>() / turned.len().max(1) as f64,
        normal_most: turned.get(turned.len() * 99 / 100).copied().unwrap_or(0.0),
    })
}

/// The angle between each two texels of two normal maps, degrees.
fn turned(a: &[u8], b: &[u8]) -> Vec<f64> {
    let unit = |t: &[u8; 4]| {
        let n = [0, 1, 2].map(|c| f64::from(t[c]) - 127.5);
        let length = n.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-9);
        n.map(|v| v / length)
    };
    let between = |(a, b): (&[u8; 4], &[u8; 4])| {
        let (a, b) = (unit(a), unit(b));
        // The chord's, which small angles keep their precision in.
        let chord = (0..3).map(|c| (a[c] - b[c]).powi(2)).sum::<f64>().sqrt();
        (2.0 * (chord / 2.0).min(1.0).asin()).to_degrees()
    };
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).map(between).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A relief of crossing weaves, their threads nine and thirteen texels wide, with scratches
    /// through them, as a normal map.
    fn weave(side: u32) -> Vec<u8> {
        let height = |x: u32, y: u32| {
            let (x, y) = (f64::from(x), f64::from(y));
            let scratch = if (x * 0.9 + y * 1.7) as i64 % 23 == 0 { 0.3 } else { 0.0 };
            (x * 0.7 + y * 0.2).sin() * 0.3 + (y * 0.5 - x * 0.1).sin() * 0.3 - scratch
        };
        let mut out = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (height(x + 1, y) - height(x, y), height(x, y + 1) - height(x, y));
                let length = (dx * dx + dy * dy + 1.0).sqrt();
                out.extend([-dx, dy, 1.0].map(|v| ((v / length * 0.5 + 0.5) * 255.0).round() as u8));
                out.push(255);
            }
        }
        out
    }

    #[test]
    fn a_normal_map_keeps_its_directions_in_every_format() {
        let side = 128;
        let normal = weave(side);
        let maps = Textures { width: side, height: side, base_color: normal.clone(), orm: normal.clone(), normal };
        let mean = |turned: Vec<f64>| turned.iter().sum::<f64>() / turned.len() as f64;
        let measured = BlockFormat::ALL.map(|format| {
            let blocks = compress(&maps, format).unwrap();
            // The same map told to be three linear channels: what it would lose as a colour.
            let as_color = mean(turned(&maps.normal, &decode(&blocks).unwrap().orm));
            (format, lost(&maps, &blocks).unwrap(), as_color)
        });
        for (format, lost, as_color) in &measured {
            let share = if *format == BlockFormat::Bc7 { 0.75 } else { 1.0 };
            assert!(lost.normal < as_color * share && lost.normal < 1.6, "against as three channels: {measured:?}");
        }
    }

    /// A map of what `at` says of each texel, 0..1.
    fn texels(side: u32, at: impl Fn(f64, f64) -> [f64; 4]) -> Vec<u8> {
        let all = (0..side * side).map(|i| at(f64::from(i % side), f64::from(i / side)));
        all.flat_map(|t| t.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
    }

    /// Maps as a client is sent them: a grained colour with a hard edge, a relief, and occlusion,
    /// roughness and metalness that vary apart.
    fn sent(side: u32) -> Textures {
        Textures {
            width: side,
            height: side,
            base_color: texels(side, |x, y| {
                let grain = (x * 0.9 + (y * 0.13).sin() * 4.0).sin() * 0.06;
                let paint = if x + y * 0.4 > 90.0 { [0.62, 0.16, 0.12] } else { [0.34, 0.27, 0.2] };
                [paint[0] + grain, paint[1] + grain * 0.8, paint[2] + grain * 0.6, 1.0]
            }),
            normal: weave(side),
            orm: texels(side, |x, y| [0.8 + (x * 0.11).sin() * 0.2, 0.6 + (y * 0.23).cos() * 0.25, 0.0, 0.0]),
        }
    }

    /// How far apart the furthest two bytes of `a` and `b` are.
    fn furthest(a: &[u8], b: &[u8]) -> u8 {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
    }

    /// Harder than a real map, where one line a block is 1 to 4 dB behind and a normal a quarter of a
    /// degree: here the pack's encoder has two paints apart, and what varies apart in channels of its
    /// own.
    #[test]
    fn what_a_client_compresses_itself_is_near_what_a_pack_holds() {
        let maps = sent(128);
        for format in BlockFormat::ALL {
            let mine = integra_model::encode::compress(maps.clone(), format).unwrap();
            assert!(mine.valid() && mine.format == format, "a whole chain, as the renderer takes it");
            let (mine, packed) = (lost(&maps, &mine).unwrap(), lost(&maps, &compress(&maps, format).unwrap()).unwrap());
            let both = format!("{format:?}: {mine:?} against {packed:?}");
            assert!(mine.color > 46.0 && mine.color > packed.color - 8.0 && mine.orm > 40.0, "{both}");
            let turned = if format == BlockFormat::Bc7 { 0.0 } else { 0.65 };
            assert!(mine.normal < packed.normal + turned, "{both}");
        }
    }

    /// A swell so slight that its facets would show: ends to few levels, or few steps, would turn it.
    #[test]
    fn a_smooth_normal_map_stays_smooth_however_it_is_compressed() {
        let swell = texels(128, |x, y| {
            let (dx, dy) = ((x * 0.03).sin() * 0.2, (y * 0.023 + x * 0.01).cos() * 0.15);
            let length = (dx * dx + dy * dy + 1.0).sqrt();
            [dx / length * 0.5 + 0.5, dy / length * 0.5 + 0.5, 0.5 / length + 0.5, 1.0]
        });
        let maps = Textures { width: 128, height: 128, base_color: swell.clone(), orm: swell.clone(), normal: swell };
        for format in BlockFormat::ALL {
            let lost = lost(&maps, &integra_model::encode::compress(maps.clone(), format).unwrap()).unwrap();
            assert!(lost.normal < 0.25 && lost.normal_most < 0.8, "{format:?}: {lost:?}");
        }
    }

    /// One colour is that colour; what is clear stays as clear beside what is not; a normal's x and y
    /// come back where the shader reads them, whichever way a block has them.
    #[test]
    fn flat_and_clear_blocks_come_back_as_they_were() {
        let side = 32;
        for format in BlockFormat::ALL {
            let through =
                |maps: &Textures| decode(&integra_model::encode::compress(maps.clone(), format).unwrap()).unwrap();
            let one = |rgba: [u8; 4]| rgba.repeat((side * side) as usize);
            for (color, normal, orm) in [
                ([200, 101, 50, 255], [128, 128, 255, 255], [255, 128, 0, 0]),
                ([0, 255, 3, 0], [40, 200, 180, 255], [0, 1, 254, 77]),
            ] {
                let flat =
                    Textures { width: side, height: side, base_color: one(color), normal: one(normal), orm: one(orm) };
                let kept = through(&flat);
                assert!(furthest(&flat.base_color, &kept.base_color) <= 1, "{format:?}: {color:?}");
                assert!(furthest(&flat.orm, &kept.orm) <= 1, "{format:?}: {orm:?}");
                assert_eq!(kept.normal[..2], normal[..2], "{format:?}");
            }
            // Cut out: leaves of one green, their edges half there; opaque blocks among them.
            let leaves = texels(side, |x, y| [0.2, 0.5, 0.1, ((x * 0.4).sin() * 3.0 + (y * 0.3).cos() * 2.0 + 0.5)]);
            // Steep one way, then the other: x alone, y alone, both.
            let steep = texels(side, |x, y| {
                let lean = |on: bool, at: f64| if on { 0.5 + (at * 0.7).sin() * 0.3 } else { 0.5 };
                [lean(y < 20.0, x), lean(y > 10.0, y), 0.9, 1.0]
            });
            let maps = Textures {
                width: side,
                height: side,
                base_color: leaves.clone(),
                normal: steep.clone(),
                orm: texels(side, |x, _| [0.5, 0.5, 0.5, x / 31.0]),
            };
            let kept = through(&maps);
            assert!(furthest(&maps.base_color, &kept.base_color) <= 16, "{format:?}");
            assert!(furthest(&maps.orm, &kept.orm) <= 2, "{format:?}");
            for (was, is) in steep.as_chunks::<4>().0.iter().zip(kept.normal.as_chunks::<4>().0) {
                assert!(furthest(&was[..2], &is[..2]) <= 12, "{format:?}: {was:?} came back as {is:?}");
            }
        }
    }

    /// Sides that are no power of two run through levels of odd sizes, whose last blocks repeat their
    /// edge; what is not whole blocks to begin with is given back.
    #[test]
    fn odd_sizes_keep_their_edges_or_are_given_back() {
        let ramp = |width: u32, height: u32| -> Vec<u8> {
            (0..width * height).map(|i| (i % width * 8 + i / width * 6) as u8).flat_map(|v| [v, v, v, 255]).collect()
        };
        for format in BlockFormat::ALL {
            let map = ramp(20, 12);
            let maps = Textures { width: 20, height: 12, base_color: map.clone(), normal: map.clone(), orm: map };
            let chain = tiers::chain(maps.clone());
            let blocks = integra_model::encode::compress(maps, format).unwrap();
            assert!(blocks.valid());
            // Each level alone, decoded as the whole blocks it is padded to: 20×12, 10×6, 5×3, 2×1, 1×1.
            assert_eq!(chain.len(), 5);
            for (level, maps) in chain.iter().enumerate() {
                let (was, width, height) = tiers::padded(&maps.base_color, maps.width, maps.height);
                let alone = |chain: &[Vec<u8>]| vec![chain[level].clone()];
                let (base_color, normal, orm) = (alone(&blocks.base_color), alone(&blocks.normal), alone(&blocks.orm));
                let kept = decode(&Blocks { format, width, height, base_color, normal, orm }).unwrap();
                let off = furthest(&was, &kept.base_color);
                assert!(off <= 6, "{format:?}, level {level}: {off} off");
            }
            let odd = Textures { width: 6, height: 2, base_color: vec![0; 48], normal: vec![1; 48], orm: vec![2; 48] };
            assert_eq!(integra_model::encode::compress(odd.clone(), format).unwrap_err(), odd);
        }
    }
}
