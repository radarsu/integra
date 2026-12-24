//! `vfx compress`: the VFX library's layers (`data/vfx/textures/*.png`, square RGBA8, linear data)
//! block-compressed as BC7 with their whole mip chain, beside each as `<name>.bc7`: what a client
//! whose GPU decodes BC7 (`texture-compression-bc`: desktop WebGPU, native) fetches and uploads as it
//! is, a quarter of the memory of RGBA8; the PNG stays the fallback (phones, WebGL2).
//!
//! The chain is the renderer's own (`integra_render`'s `vfx.rs`: each level the rounded mean of the
//! 2×2 texels under it, [`VFX_MIPS`] levels), so a compressed library mips exactly as an uploaded
//! PNG would. A frame cell of a flipbook is a multiple of 4 texels down to the last level (8×8
//! books of 2048, 1024 or 512 layers), so no block straddles two frames. The encoder is Intel's ISPC
//! texture compressor (`intel_tex_2`, MIT), deterministic, at its slow alpha setting: the layers are
//! data (lightmaps, opacity, emission, motion vectors), every channel weighed alike.
//!
//! A `.bc7` file: `IBC7`, then little-endian u32s: the side of level 0, the number of levels; then
//! each level's blocks in order (16 bytes a 4×4 block, row by row), level 0 first.
//!
//! `--check` decodes each level 0 again (`texture2ddecoder`) and reports what it lost per channel
//! (the largest error, the root mean square, and the share of texels off by more than 8 of 255);
//! `--decoded DIR` writes those decodings as PNGs to look at.

use std::path::{Path, PathBuf};

use integra_model::tiers::{self, BLOCK};
use serde_json::{Value, json};

/// The levels a layer's chain has (the renderer's `VFX_MIPS`): the full size and four halvings.
pub const VFX_MIPS: u32 = 5;
const MAGIC: &[u8; 4] = b"IBC7";

#[derive(clap::Args)]
pub struct Compress {
    /// Layer PNGs; each gets `<name>.bc7` beside it.
    #[arg(required = true)]
    pub files: Vec<PathBuf>,
    /// Decode each again and report what compression lost, per channel.
    #[arg(long)]
    pub check: bool,
    /// Write each decoded level 0 as a PNG into this directory (with `--check`).
    #[arg(long)]
    pub decoded: Option<PathBuf>,
}

pub fn compress(job: Compress) -> Result<Value, String> {
    let mut layers = Vec::new();
    for file in &job.files {
        let (side, rgba) = read_png(file)?;
        let levels = chain(&rgba, side);
        let blocks: Vec<Vec<u8>> = levels.iter().map(|(s, l)| bc7(l, *s)).collect();
        let mut out = Vec::with_capacity(12 + blocks.iter().map(Vec::len).sum::<usize>());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&side.to_le_bytes());
        out.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
        for b in &blocks {
            out.extend_from_slice(b);
        }
        let target = file.with_extension("bc7");
        std::fs::write(&target, &out).map_err(|e| format!("{}: {e}", target.display()))?;
        let mut report = json!({ "file": target, "side": side, "levels": blocks.len(), "bytes": out.len() });
        if job.check {
            let decoded = decode_level(&blocks[0], side)?;
            report["lost"] = lost(&rgba, &decoded);
            if let Some(dir) = &job.decoded {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                let name = file.file_name().ok_or("a layer file has no name")?;
                write_png(&dir.join(name), side, &decoded)?;
            }
        }
        layers.push(report);
    }
    Ok(json!({ "ok": true, "layers": layers }))
}

/// A layer's mip chain as the renderer makes it: (side, RGBA8 texels) for each level.
pub fn chain(rgba: &[u8], side: u32) -> Vec<(u32, Vec<u8>)> {
    let count = VFX_MIPS.min(side.trailing_zeros() + 1);
    let mut levels = vec![(side, rgba.to_vec())];
    for _ in 1..count {
        let (s, last) = levels.last().expect("level 0 is there");
        let half = halve(last, *s);
        levels.push((s / 2, half));
    }
    levels
}

/// The renderer's halving (`integra_render`'s `vfx.rs` `halve`): each texel the rounded mean of the
/// four under it.
fn halve(level: &[u8], side: u32) -> Vec<u8> {
    let s = side as usize;
    let h = (s / 2).max(1);
    let mut out = vec![0u8; h * h * 4];
    for y in 0..h {
        for x in 0..h {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = (((y * 2 + dy).min(s - 1)) * s + (x * 2 + dx).min(s - 1)) * 4;
                for (c, total) in sum.iter_mut().enumerate() {
                    *total += u32::from(level[i + c]);
                }
            }
            let o = (y * h + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + 2) / 4) as u8;
            }
        }
    }
    out
}

/// One level as BC7 blocks (padded to whole ones), split in strips of block rows over the machine's threads.
fn bc7(rgba: &[u8], side: u32) -> Vec<u8> {
    let (texels, side, _) = tiers::padded(rgba, side, side);
    let rows = (side / BLOCK) as usize;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16).min(rows);
    let per = rows.div_ceil(threads);
    let row_bytes = side as usize * 4 * 4;
    let settings = intel_tex_2::bc7::alpha_slow_settings();
    let strips: Vec<&[u8]> = texels.chunks(per * row_bytes).collect();
    std::thread::scope(|scope| {
        let jobs: Vec<_> = strips
            .iter()
            .map(|strip| {
                let height = (strip.len() / (side as usize * 4)) as u32;
                scope.spawn(move || {
                    let surface = intel_tex_2::RgbaSurface { data: strip, width: side, height, stride: side * 4 };
                    intel_tex_2::bc7::compress_blocks(&settings, &surface)
                })
            })
            .collect();
        jobs.into_iter().flat_map(|j| j.join().expect("the encoder does not panic")).collect()
    })
}

/// A `.bc7` file's side and levels' blocks.
pub fn parse(bytes: &[u8]) -> Result<(u32, Vec<&[u8]>), String> {
    if bytes.len() < 12 || &bytes[..4] != MAGIC {
        return Err("not a .bc7 layer (no IBC7 header)".into());
    }
    let side = u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes"));
    let count = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes"));
    let mut at = 12;
    let mut levels = Vec::new();
    for k in 0..count {
        let s = (side >> k).max(4) as usize;
        let n = (s / 4) * (s / 4) * 16;
        levels.push(bytes.get(at..at + n).ok_or("a .bc7 layer cut short")?);
        at += n;
    }
    Ok((side, levels))
}

fn decode_level(blocks: &[u8], side: u32) -> Result<Vec<u8>, String> {
    let mut pixels = vec![0u32; (side * side) as usize];
    texture2ddecoder::decode_bc7(blocks, side as usize, side as usize, &mut pixels)?;
    Ok(pixels
        .iter()
        .flat_map(|p| {
            let [b, g, r, a] = p.to_le_bytes();
            [r, g, b, a]
        })
        .collect())
}

/// Per channel: the largest error, the root mean square, and the share of texels off by more than 8.
fn lost(source: &[u8], decoded: &[u8]) -> Value {
    let mut out = Vec::new();
    for c in 0..4 {
        let (mut most, mut sum, mut far) = (0i32, 0f64, 0usize);
        for (s, d) in source.chunks(4).zip(decoded.chunks(4)) {
            let e = (i32::from(s[c]) - i32::from(d[c])).abs();
            most = most.max(e);
            sum += f64::from(e * e);
            far += usize::from(e > 8);
        }
        let n = (source.len() / 4) as f64;
        out.push(json!({ "max": most, "rms": (sum / n).sqrt(), "over_8": far as f64 / n }));
    }
    Value::Array(out)
}

fn read_png(path: &Path) -> Result<(u32, Vec<u8>), String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| format!("{}: {e}", path.display()))?;
    if info.width != info.height || !info.width.is_power_of_two() || info.width < 4 {
        return Err(format!("{}: {}×{}: a layer is square, a power of two a side", path.display(), info.width, info.height));
    }
    let n = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer[..n * 4].to_vec(),
        png::ColorType::Rgb => buffer[..n * 3].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        other => return Err(format!("{}: colour type {other:?}", path.display())),
    };
    Ok((info.width, rgba))
}

fn write_png(path: &Path, side: u32, rgba: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), side, side);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header().and_then(|mut w| w.write_image_data(rgba)).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64-texel layer (smooth ramps in every channel, as lightmaps and motion vectors are) as a `.bc7`
    /// file: five levels, each a quarter of the last, read back whole, and level 0 decoded within a
    /// few steps of 255 in every channel.
    #[test]
    fn a_layer_compresses_with_its_chain_and_decodes_close_to_itself() {
        let side = 64u32;
        let rgba: Vec<u8> = (0..side * side)
            .flat_map(|i| {
                let (x, y) = (i % side, i / side);
                [(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8, 255 - (x * 2) as u8]
            })
            .collect();
        let levels = chain(&rgba, side);
        assert_eq!(levels.iter().map(|(s, _)| *s).collect::<Vec<_>>(), [64, 32, 16, 8, 4]);
        let blocks: Vec<Vec<u8>> = levels.iter().map(|(s, l)| bc7(l, *s)).collect();
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&side.to_le_bytes());
        file.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
        blocks.iter().for_each(|b| file.extend_from_slice(b));
        let (read_side, read) = parse(&file).unwrap();
        assert_eq!((read_side, read.len(), read[0].len(), read[4].len()), (64, 5, 16 * 16 * 16, 16));
        let decoded = decode_level(read[0], side).unwrap();
        let worst = rgba.iter().zip(&decoded).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
        assert!(worst <= 6, "worst channel {worst} steps off");
    }

    /// A 16-texel layer's last levels are 2 texels and 1, under one block: each is padded to one with its edge texels.
    #[test]
    fn levels_smaller_than_a_block_are_padded_to_one() {
        let side = 16u32;
        let rgba: Vec<u8> = (0..side * side).flat_map(|i| [(i % side * 16) as u8, (i / side * 16) as u8, 90, 255]).collect();
        let levels = chain(&rgba, side);
        assert_eq!(levels.iter().map(|(s, _)| *s).collect::<Vec<_>>(), [16, 8, 4, 2, 1]);
        for (side, level) in &levels[3..] {
            let block = bc7(level, *side);
            assert_eq!(block.len(), 16);
            let decoded = decode_level(&block, 4).unwrap();
            for (i, texel) in decoded.chunks(4).enumerate() {
                let (x, y) = ((i as u32 % 4).min(side - 1), (i as u32 / 4).min(side - 1));
                let meant = &level[((y * side + x) * 4) as usize..][..4];
                let off = meant.iter().zip(texel).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(off <= 6, "side {side}, texel {i}: {off} steps off");
            }
        }
    }
}
