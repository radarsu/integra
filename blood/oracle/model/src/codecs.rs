use integra_math::hash::fnv64;
use integra_math::{hash::Fnv64, random::Rng};
use integra_model::math::V3;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

/// `width`×`height` RGBA8: ramps, noise by areas, and flat stretches.
pub fn picture(r: &mut Rng, width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let noisy = (x / 16 + y / 16) % 3 == 0;
            for c in 0..4u32 {
                let ramp = (x * (c + 1) + y * 3) / 2 % 256;
                let noise = if noisy { r.below(24 + c * 40) } else { 0 };
                out.push(if (x / 32) % 4 == 3 { 40 * c as u8 } else { (ramp + noise) as u8 });
            }
        }
    }
    out
}

pub fn deflate() -> u64 {
    let r = &mut Rng::seeded(11);
    let mut h = Fnv64::default();
    for (n, range) in [(0, 1), (1, 9), (40, 3), (47, 2), (300, 4), (5_000, 256), (120_000, 256), (200_000, 3), (300_000, 40), (70_000, 1)] {
        // Now and then a stretch from before comes again.
        let mut bytes: Vec<u8> = Vec::new();
        while bytes.len() < n {
            if bytes.len() > 500 && r.below(60) == 0 {
                let length = 3 + r.below(400) as usize;
                let from = r.below((bytes.len() - 450) as u32) as usize;
                for k in 0..length.min(n - bytes.len()) {
                    bytes.push(bytes[from + k]);
                }
            } else {
                bytes.push(r.below(range) as u8);
            }
        }
        h.write_u64(fnv64(&bytes));
        h.write_u64(fnv64(&miniz_oxide::deflate::compress_to_vec(&bytes, 9)));
    }
    h.finish()
}

pub fn encode_png(width: u32, height: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.set_filter(png::Filter::Adaptive);
    encoder.write_header().unwrap().write_image_data(pixels).unwrap();
    out
}

pub const SIZES: [(u32, u32); 6] = [(1, 1), (3, 5), (8, 8), (37, 21), (200, 130), (300, 257)];

pub fn png() -> u64 {
    let r = &mut Rng::seeded(12);
    let mut h = Fnv64::default();
    for (w, hh) in SIZES {
        let p = picture(r, w, hh);
        let gray: Vec<u8> = p.chunks(4).map(|c| c[3]).collect();
        h.write_u64(fnv64(&encode_png(w, hh, png::ColorType::Rgba, &p)));
        h.write_u64(fnv64(&encode_png(w, hh, png::ColorType::Grayscale, &gray)));
    }
    h.finish()
}

fn encode_jpeg(w: u32, h: u32, rgba: &[u8], quality: u8, sampling: SamplingFactor, progressive: bool) -> Vec<u8> {
    let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    let mut e = Encoder::new(&mut out, quality);
    e.set_sampling_factor(sampling);
    e.set_progressive(progressive);
    e.encode(&rgb, w as u16, h as u16, ColorType::Rgb).unwrap();
    out
}

fn decoded(bytes: &[u8]) -> u64 {
    let image = integra_model::gltf::EncodedImage { name: String::new(), bytes: bytes.to_vec() }.decode().unwrap();
    fnv64(&image.rgba)
}

pub fn jpeg() -> u64 {
    let r = &mut Rng::seeded(13);
    let mut h = Fnv64::default();
    for (w, hh) in SIZES {
        let p = picture(r, w, hh);
        for quality in [30, 92, 95] {
            let bytes = encode_jpeg(w, hh, &p, quality, SamplingFactor::R_4_4_4, false);
            h.write_u64(fnv64(&bytes));
            h.write_u64(decoded(&bytes));
        }
    }
    h.finish()
}

/// Files of kinds the engine reads but never writes, and what they decode to.
pub fn fixtures() -> u64 {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../model/fixtures");
    std::fs::create_dir_all(dir).unwrap();
    let r = &mut Rng::seeded(14);
    let p = picture(r, 45, 38);
    let mut h = Fnv64::default();
    for (name, sampling, progressive) in [
        ("420.jpg", SamplingFactor::R_4_2_0, false),
        ("422-progressive.jpg", SamplingFactor::R_4_2_2, true),
        ("440.jpg", SamplingFactor::R_4_4_0, false),
        ("411-progressive.jpg", SamplingFactor::R_4_1_1, true),
    ] {
        let bytes = encode_jpeg(45, 38, &p, 60, sampling, progressive);
        std::fs::write(format!("{dir}/{name}"), &bytes).unwrap();
        h.write_u64(decoded(&bytes));
    }
    h.finish()
}

/// The golden tests' SVGs drawn into one atlas, and where in it each one is.
pub fn decals() -> u64 {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../model/fixtures");
    let mut h = Fnv64::default();
    let decals: Vec<_> = ["fills", "strokes", "hairs", "paints", "layers", "edges"]
        .iter()
        .enumerate()
        .map(|(i, name)| integra_model::recipe::Decal {
            name: name.to_string(),
            svg: std::fs::read_to_string(format!("{dir}/{name}.svg")).unwrap(),
            source: format!("{name}.svg"),
            size: [0.1 + i as f32 * 0.05, 0.2],
            pixels: 96 + i as u32 * 30,
            flip: i % 2 == 1,
            bone: 0,
            origin: V3::ZERO,
            facing: V3::ZERO,
            up: V3::ZERO,
            right: V3::ZERO,
            depth: 0.0,
            materials: 0,
        })
        .collect();
    let drawn = integra_model::decal::rasterise(&decals).unwrap();
    drawn.atlas.levels.iter().for_each(|l| h.write(l));
    for x in drawn.rects.as_flattened() {
        h.write_u64(x.to_bits() as u64);
    }
    h.finish()
}

fn put_chunk(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    let from = out.len();
    out.extend(name);
    out.extend(body);
    // The CRC of PNG, a bit at a time.
    let crc = !out[from..].iter().fold(!0u32, |c, &b| (0..8).fold(c ^ u32::from(b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }));
    out.extend(crc.to_be_bytes());
}

const PASSES: [[u32; 4]; 7] = [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]];

/// A PNG of any kind (its colour type and depth), of bytes half of them zero under every filter there is.
fn any_png(r: &mut Rng, [w, h]: [u32; 2], kind: u8, depth: u8, interlaced: bool, clear: bool) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let mut head = [w.to_be_bytes(), h.to_be_bytes()].concat();
    head.extend([depth, kind, 0, 0, u8::from(interlaced)]);
    put_chunk(&mut out, b"IHDR", &head);
    if kind == 3 {
        // Fewer colours than there are indices.
        let colours: Vec<u8> = (0..[2, 3, 5, 200][depth.ilog2() as usize] * 3).map(|_| r.below(256) as u8).collect();
        put_chunk(&mut out, b"PLTE", &colours);
    }
    if clear {
        put_chunk(&mut out, b"tRNS", &[[0u8; 6].as_slice(), &[7, 200]].concat()[..[2, 0, 6, 2][kind as usize]]);
    }
    let bits = [1, 0, 3, 1, 2, 0, 4][kind as usize] * u32::from(depth);
    let mut rows = Vec::new();
    for [x, y, dx, dy] in if interlaced { PASSES.to_vec() } else { vec![[0, 0, 1, 1]] } {
        if x >= w || y >= h {
            continue;
        }
        for _ in 0..(h - y).div_ceil(dy) {
            rows.push(r.below(5) as u8);
            for _ in 0..((w - x).div_ceil(dx) * bits).div_ceil(8) {
                rows.push(if r.below(2) == 0 { 0 } else { r.below(256) as u8 });
            }
        }
    }
    put_chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&rows, 9));
    put_chunk(&mut out, b"IEND", &[]);
    out
}

/// PNGs of every colour type, depth and interlacing, with and without a clear colour, decoded.
pub fn png_kinds() -> u64 {
    let r = &mut Rng::seeded(15);
    let mut h = Fnv64::default();
    for size in [[13, 9], [1, 1], [5, 3], [2, 17]] {
        for (kind, depths) in [(0u8, [1u8, 2, 4, 8, 16].as_slice()), (2, &[8, 16]), (3, &[1, 2, 4, 8]), (4, &[8, 16]), (6, &[8, 16])] {
            for &depth in depths {
                for interlaced in [false, true] {
                    for clear in [false, true] {
                        if !clear || kind < 4 {
                            h.write_u64(decoded(&any_png(r, size, kind, depth, interlaced, clear)));
                        }
                    }
                }
            }
        }
    }
    h.finish()
}

/// What the decoders make of files they should not be given, a line each; writes the gray and the CMYK fixture.
pub fn odd() {
    let r = &mut Rng::seeded(16);
    let whole = any_png(r, [6, 5], 2, 8, false, true);
    let say = |name: &str, bytes: &[u8]| match integra_model::gltf::decode_image(bytes) {
        Ok(i) => println!("{name}: {}x{} {:016x}", i.width, i.height, fnv64(&i.rgba)),
        Err(e) => println!("{name}: refused, {e}"),
    };
    say("whole", &whole);
    let find = |bytes: &[u8], name: &[u8]| bytes.windows(4).position(|w| w == name).unwrap();
    let with = |at: usize, x: u8| {
        let mut b = whole.clone();
        b[at] ^= x;
        b
    };
    say("damaged tRNS", &with(find(&whole, b"tRNS") + 5, 1));
    say("damaged IDAT crc", &with(find(&whole, b"IEND") - 5, 1));
    say("no IEND", &whole[..find(&whole, b"IEND") - 4]);
    say("half an IEND", &whole[..whole.len() - 2]);
    let insert = |name: &[u8; 4], body: &[u8], at: usize, spoil: bool| {
        let mut chunk = Vec::new();
        put_chunk(&mut chunk, name, body);
        if spoil {
            *chunk.last_mut().unwrap() ^= 1;
        }
        let mut b = whole.clone();
        b.splice(at..at, chunk);
        b
    };
    let before_data = find(&whole, b"IDAT") - 4;
    say("a text", &insert(b"tEXt", b"a\0b", before_data, false));
    say("a damaged text", &insert(b"tEXt", b"a\0b", before_data, true));
    say("an unknown critical", &insert(b"ABCD", b"ab", before_data, false));
    say("a second IDAT after a text", &insert(b"IDAT", b"", find(&whole, b"IEND") - 4, false));
    say("data after its end", &[&whole[..], b"more"].concat());
    for (name, kind, depth) in [("palette of 16", 3u8, 16u8), ("rgb of 4", 2, 4), ("gray of 3", 0, 3)] {
        let mut b = Vec::from(&whole[..8]);
        let mut head = [6u32.to_be_bytes(), 5u32.to_be_bytes()].concat();
        head.extend([depth, kind, 0, 0, 0]);
        put_chunk(&mut b, b"IHDR", &head);
        put_chunk(&mut b, b"PLTE", &[1, 2, 3]);
        b.extend(&whole[before_data..]);
        say(name, &b);
    }
    for (name, tail) in [("compression 1", [8u8, 2, 1, 0, 0]), ("filter 1", [8, 2, 0, 1, 0]), ("interlace 2", [8, 2, 0, 0, 2]), ("no palette", [8, 3, 0, 0, 0])] {
        let mut b = Vec::from(&whole[..8]);
        put_chunk(&mut b, b"IHDR", &[&6u32.to_be_bytes()[..], &5u32.to_be_bytes(), &tail].concat());
        b.extend(&whole[before_data..]);
        say(name, &b);
    }
    let huge = {
        let mut b = Vec::from(&whole[..8]);
        put_chunk(&mut b, b"IHDR", &[&0x7fff_ffffu32.to_be_bytes()[..], &0x7fff_ffffu32.to_be_bytes(), &[16, 6, 0, 0, 0]].concat());
        b.extend(&whole[before_data..]);
        b
    };
    say("huge", &huge);
    for (name, components) in [("cmyk jpeg", ColorType::Cmyk), ("gray jpeg", ColorType::Luma)] {
        let mut out = Vec::new();
        let n = if name == "gray jpeg" { 1 } else { 4 };
        Encoder::new(&mut out, 80).encode(&(0..9 * 7 * n).map(|i| (i * 5) as u8).collect::<Vec<_>>(), 9, 7, components).unwrap();
        say(name, &out);
        std::fs::write(format!("{}/../../model/fixtures/{}.jpg", env!("CARGO_MANIFEST_DIR"), &name[..4]), out).unwrap();
    }
}

/// The fixtures damaged a byte or two at a time, or cut short: what each decodes to (0: refused).
pub fn damaged() -> u64 {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../model/fixtures");
    let mut h = Fnv64::default();
    for name in ["420", "422-progressive", "440", "411-progressive"] {
        let whole = std::fs::read(format!("{dir}/{name}.jpg")).unwrap();
        let r = &mut Rng::seeded(17);
        for i in 0..250 {
            let mut bytes = whole.clone();
            if i % 5 == 0 {
                bytes.truncate(r.below(whole.len() as u32) as usize);
            } else {
                for _ in 0..1 + r.below(2) {
                    let at = r.below(if i % 5 == 1 { 700 } else { whole.len() as u32 }) as usize;
                    bytes[at] = r.below(256) as u8;
                }
            }
            h.write_u64(integra_model::gltf::decode_image(&bytes).map_or(0, |i| fnv64(&i.rgba)));
        }
    }
    h.finish()
}
