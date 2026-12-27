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
//! A client compresses the RGBA8 maps it is sent itself (`integra_model::encode`, BC7's mode 6 and BC5
//! in Rust: of real props' maps within 5 dB of these encoders' colour, and the same normals).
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

    /// Maps as a client is sent them: a grained colour with a hard edge, a relief, and occlusion,
    /// roughness and metalness that vary apart.
    #[test]
    fn what_a_client_compresses_itself_is_near_what_a_pack_holds() {
        let side = 128u32;
        let texel = |f: fn(f64, f64) -> [f64; 4]| -> Vec<u8> {
            let at = (0..side * side).map(|i| f(f64::from(i % side), f64::from(i / side)));
            at.flat_map(|t| t.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
        };
        let maps = Textures {
            width: side,
            height: side,
            base_color: texel(|x, y| {
                let grain = (x * 0.9 + (y * 0.13).sin() * 4.0).sin() * 0.06;
                let paint = if x + y * 0.4 > 90.0 { [0.62, 0.16, 0.12] } else { [0.34, 0.27, 0.2] };
                [paint[0] + grain, paint[1] + grain * 0.8, paint[2] + grain * 0.6, 1.0]
            }),
            normal: weave(side),
            orm: texel(|x, y| [0.8 + (x * 0.11).sin() * 0.2, 0.6 + (y * 0.23).cos() * 0.25, 0.0, 0.0]),
        };
        let mine = integra_model::encode::compress(maps.clone()).unwrap();
        assert!(mine.valid(), "a whole chain, as the renderer takes it");
        let packed = compress(&maps, BlockFormat::Bc7).unwrap();
        let (mine, packed) = (lost(&maps, &mine).unwrap(), lost(&maps, &packed).unwrap());
        let both = format!("{mine:?} against {packed:?}");
        assert!(mine.color > 36.0 && mine.orm > 33.0, "{both}");
        assert!(mine.normal < packed.normal * 1.05, "{both}");
        // Blocks of one colour are that colour.
        let one = |rgba: [u8; 4]| rgba.repeat((side * side) as usize);
        let flat = Textures {
            base_color: one([200, 101, 50, 255]),
            normal: one([128, 128, 255, 255]),
            orm: one([255, 128, 0, 0]),
            ..maps
        };
        let kept = decode(&integra_model::encode::compress(flat.clone()).unwrap()).unwrap();
        for (was, is) in flat.base_color.iter().chain(&flat.orm).zip(kept.base_color.iter().chain(&kept.orm)) {
            assert!(was.abs_diff(*is) <= 1, "{was} held as {is}");
        }
        // What is not whole blocks is given back.
        let odd = Textures { width: 6, height: 2, base_color: vec![0; 48], normal: vec![0; 48], orm: vec![0; 48] };
        assert!(integra_model::encode::compress(odd).is_err());
    }
}
