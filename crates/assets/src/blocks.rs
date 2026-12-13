//! Block-compressing a model's surface maps (`integra_model::tiers::Blocks`) with native
//! encoders: BC7 with Intel's ISPC texture compressor (`intel_tex_2`), ASTC 4×4 with Arm's
//! astcenc (`ctt-astcenc`). Each level is split into strips of block rows encoded on as many
//! threads as the machine offers (blocks are independent, so the strips' blocks are the level's).
//! Decoding (for checking what a format loses) uses astcenc for ASTC and `texture2ddecoder` for BC7.

use integra_model::bake::Textures;
use integra_model::tiers::{self, BLOCK, BLOCK_BYTES, BlockFormat, Blocks};

/// What a map holds, which an encoder weighs differently.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Map {
    /// sRGB colour with coverage in alpha.
    Color,
    /// Linear data (a tangent-space normal, occlusion/roughness/metalness/subsurface).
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
        blocks.normal.push(encode(&level.normal, level.width, level.height, format, Map::Linear)?);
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

fn astc(texels: &[u8], width: u32, height: u32, map: Map) -> Result<Vec<u8>, String> {
    use ctt_astcenc::{Context, Flags, Preset, Profile, Swizzle, bindings};
    let profile = if map == Map::Color { Profile::LdrSrgb } else { Profile::Ldr };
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
    context.compress(&mut image, Swizzle::IDENTITY, &mut out).map_err(|e| format!("astcenc: {e}"))?;
    Ok(out)
}

/// Blocks' top level decoded back to RGBA8 (what a GPU samples there), each map.
pub fn decode(blocks: &Blocks) -> Result<Textures, String> {
    let (w, h) = (blocks.width, blocks.height);
    let map = |level: &[u8], color: bool| -> Result<Vec<u8>, String> {
        match blocks.format {
            BlockFormat::Bc7 => {
                let mut pixels = vec![0u32; (w * h) as usize];
                texture2ddecoder::decode_bc7(level, w as usize, h as usize, &mut pixels)?;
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
                let profile = if color { Profile::LdrSrgb } else { Profile::Ldr };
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
    Ok(Textures {
        width: w,
        height: h,
        base_color: map(&blocks.base_color[0], true)?,
        normal: map(&blocks.normal[0], false)?,
        orm: map(&blocks.orm[0], false)?,
    })
}
