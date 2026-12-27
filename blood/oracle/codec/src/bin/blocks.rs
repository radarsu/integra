//! Block compression as the engine's crates do it, on one thread, so `ig.codec` can be held
//! against it:
//!
//!     blocks <verb> <in> <out> [width height]
//!
//! `bc7-basic`, `bc7-slow`, `bc5` (red and green alone), `astc-color` and `astc-linear` read raw RGBA behind a
//! 4+4 byte width and height; `unbc7`, `unbc5`, `unastc-color` and `unastc-linear` read blocks and need the size
//! named.
//! `psnr` reads two raw images and prints the error of all four channels and of the colour alone.

use ctt_astcenc::{Context, Flags, Preset, Profile, Swizzle, bindings};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (verb, input, output) = (args[1].as_str(), &args[2], &args[3]);
    let data = std::fs::read(input).unwrap();
    let side = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    let out = match verb {
        "bc7-basic" | "bc7-slow" => {
            let (width, height) = (side(0), side(4));
            let surface = intel_tex_2::RgbaSurface { data: &data[8..], width, height, stride: width * 4 };
            let settings = match verb {
                "bc7-slow" => intel_tex_2::bc7::alpha_slow_settings(),
                _ => intel_tex_2::bc7::alpha_basic_settings(),
            };
            intel_tex_2::bc7::compress_blocks(&settings, &surface)
        }
        "bc5" => {
            let (width, height) = (side(0), side(4));
            let two: Vec<u8> = data[8..].as_chunks::<4>().0.iter().flat_map(|t| [t[0], t[1]]).collect();
            intel_tex_2::bc5::compress_blocks(&intel_tex_2::RgSurface { data: &two, width, height, stride: width * 2 })
        }
        "astc-color" | "astc-linear" => {
            let (width, height) = (side(0), side(4));
            let mut context = context(verb == "astc-color", Preset::Medium, Flags::USE_DECODE_UNORM8);
            let mut out = vec![0u8; (width / 4 * height / 4) as usize * 16];
            let mut texels = data[8..].to_vec();
            let mut plane = texels.as_mut_ptr().cast::<std::ffi::c_void>();
            context.compress(&mut image(width, height, &mut plane), Swizzle::IDENTITY, &mut out).unwrap();
            out
        }
        "unbc7" | "unbc5" => {
            let (width, height) = (args[4].parse::<u32>().unwrap(), args[5].parse::<u32>().unwrap());
            let mut pixels = vec![0u32; (width * height) as usize];
            let decode = if verb == "unbc5" { texture2ddecoder::decode_bc5 } else { texture2ddecoder::decode_bc7 };
            decode(&data, width as usize, height as usize, &mut pixels).unwrap();
            let rgba = pixels.iter().flat_map(|p| {
                let [b, g, r, a] = p.to_le_bytes();
                [r, g, b, a]
            });
            sized(width, height, rgba.collect())
        }
        "unastc-color" | "unastc-linear" => {
            let (width, height) = (args[4].parse::<u32>().unwrap(), args[5].parse::<u32>().unwrap());
            let mut context = context(verb == "unastc-color", Preset::Fast, Flags::DECOMPRESS_ONLY);
            let mut out = vec![0u8; (width * height * 4) as usize];
            let mut plane = out.as_mut_ptr().cast::<std::ffi::c_void>();
            context.decompress(&data, &mut image(width, height, &mut plane), Swizzle::IDENTITY).unwrap();
            sized(width, height, out)
        }
        "psnr" => {
            let other = std::fs::read(output).unwrap();
            let (mut color, mut alpha) = (0u64, 0u64);
            for (i, (&a, &b)) in data[8..].iter().zip(&other[8..]).enumerate() {
                let error = (a as i64 - b as i64).pow(2) as u64;
                if i % 4 == 3 { alpha += error } else { color += error }
            }
            let texels = ((data.len() - 8) / 4) as f64;
            let decibels = |error: u64, count: f64| 10.0 * (65025.0 * count / error as f64).log10();
            println!("rgba {:.2} rgb {:.2}", decibels(color + alpha, texels * 4.0), decibels(color, texels * 3.0));
            return;
        }
        _ => panic!("no such verb: {verb}"),
    };
    std::fs::write(output, out).unwrap();
}

fn context(color: bool, preset: Preset, flags: Flags) -> Context {
    let profile = if color { Profile::LdrSrgb } else { Profile::Ldr };
    Context::new(&ctt_astcenc::config_init(profile, 4, 4, 1, preset, flags).unwrap()).unwrap()
}

fn image(width: u32, height: u32, plane: &mut *mut std::ffi::c_void) -> bindings::astcenc_image {
    bindings::astcenc_image {
        dim_x: width,
        dim_y: height,
        dim_z: 1,
        data_type: bindings::astcenc_type_ASTCENC_TYPE_U8,
        data: plane,
    }
}

fn sized(width: u32, height: u32, rgba: Vec<u8>) -> Vec<u8> {
    [&width.to_le_bytes()[..], &height.to_le_bytes()[..], &rgba[..]].concat()
}
