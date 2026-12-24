//! What the engine's crates make of a file, so `ig.codec` can be held against them:
//!
//!     formats <verb> <in> <out> [numbers…]
//!
//! `brotli Q W`, `gzip L`, `deflate`, `lz4` compress and `unbrotli`, `ungzip`, `inflate`, `unlz4`
//! undo it. `png`/`jpeg Q` write an image from raw RGBA behind a 4+4 byte width and height;
//! `unpng`/`unjpeg` read one into the same form.

use std::io::{Read, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (verb, input, output) = (args[1].as_str(), &args[2], &args[3]);
    let number = |i: usize| args[4 + i].parse::<u32>().unwrap();
    let data = std::fs::read(input).unwrap();
    let side = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    let out = match verb {
        "brotli" => {
            let params = brotli::enc::BrotliEncoderParams {
                quality: number(0) as i32,
                lgwin: number(1) as i32,
                size_hint: data.len(),
                ..Default::default()
            };
            let mut out = Vec::new();
            brotli::BrotliCompress(&mut &data[..], &mut out, &params).unwrap();
            out
        }
        "unbrotli" => {
            let mut out = Vec::new();
            brotli::BrotliDecompress(&mut &data[..], &mut out).unwrap();
            out
        }
        "gzip" => {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(number(0)));
            encoder.write_all(&data).unwrap();
            encoder.finish().unwrap()
        }
        "ungzip" => {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(&data[..]).read_to_end(&mut out).unwrap();
            out
        }
        "deflate" => miniz_oxide::deflate::compress_to_vec(&data, 9),
        "inflate" => miniz_oxide::inflate::decompress_to_vec(&data).unwrap(),
        "lz4" => lz4_flex::compress_prepend_size(&data),
        "unlz4" => lz4_flex::decompress_size_prepended(&data).unwrap(),
        "png" => {
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, side(0), side(4));
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::High);
            encoder.write_header().unwrap().write_image_data(&data[8..]).unwrap();
            out
        }
        "unpng" => {
            let mut decoder = png::Decoder::new(std::io::Cursor::new(&data));
            decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut reader = decoder.read_info().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut pixels).unwrap();
            let count = (info.width * info.height) as usize;
            let rgba = match info.color_type {
                png::ColorType::Rgba => pixels[..count * 4].to_vec(),
                png::ColorType::Rgb => pixels[..count * 3].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
                png::ColorType::GrayscaleAlpha => pixels[..count * 2].chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
                _ => pixels[..count].iter().flat_map(|&g| [g, g, g, 255]).collect(),
            };
            sized(info.width, info.height, rgba)
        }
        "jpeg" => {
            let mut out = Vec::new();
            let mut encoder = jpeg_encoder::Encoder::new(&mut out, number(0) as u8);
            encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
            let rgb: Vec<u8> = data[8..].chunks(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
            encoder.encode(&rgb, side(0) as u16, side(4) as u16, jpeg_encoder::ColorType::Rgb).unwrap();
            out
        }
        "unjpeg" => {
            let mut decoder = jpeg_decoder::Decoder::new(&data[..]);
            let pixels = decoder.decode().unwrap();
            let info = decoder.info().unwrap();
            let rgba = match info.pixel_format {
                jpeg_decoder::PixelFormat::RGB24 => pixels.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
                _ => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            };
            sized(info.width as u32, info.height as u32, rgba)
        }
        _ => panic!("no such verb: {verb}"),
    };
    std::fs::write(output, out).unwrap();
}

fn sized(width: u32, height: u32, rgba: Vec<u8>) -> Vec<u8> {
    [&width.to_le_bytes()[..], &height.to_le_bytes()[..], &rgba[..]].concat()
}
