//! A library's layers decoded from their PNG files, or read from their BC7 files (`<name>.bc7`
//! beside each PNG, the whole mip chain block-compressed: `integra-assets vfx compress`), ready for
//! the renderer ([`integra_render::VfxLibrary`]). A renderer that decodes BC7 is given the blocks as
//! they are (a quarter of the memory); one that does not, the PNGs' texels.

use crate::library::Library;

/// Every layer's RGBA8 texels, in layer order, all `size` texels square, and (read from the BC7
/// files) every layer's mip chain as BC7 blocks, level 0 first: one or both.
pub struct Layers {
    pub size: u32,
    pub texels: Vec<Vec<u8>>,
    pub blocks: Vec<Vec<Vec<u8>>>,
}

/// A layer's BC7 file's name: its PNG's, `.bc7` in place of `.png`.
pub fn bc7_file(png: &str) -> String {
    format!("{}.bc7", png.strip_suffix(".png").unwrap_or(png))
}

impl Layers {
    /// Each of `library`'s layer files read by `read` (by file name) and decoded. Every layer must
    /// be a square RGBA8 PNG of one size.
    pub fn decode(library: &Library, read: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Layers, String> {
        let mut layers = Layers::empty();
        for file in library.layer_files() {
            let bytes = read(file).ok_or_else(|| format!("vfx layer `{file}` is missing"))?;
            layers.push(file, &bytes)?;
        }
        layers.size = layers.size.max(1);
        Ok(layers)
    }

    /// Each of `library`'s layers' BC7 files (`bc7_file`) read by `read`, added to these
    /// (decoded from the PNGs already, or empty): their blocks are what a renderer that decodes BC7 is
    /// given. Every one must be there, as many texels square as the PNGs.
    pub fn with_bc7(mut self, library: &Library, read: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Layers, String> {
        for file in library.layer_files() {
            let name = bc7_file(file);
            let bytes = read(&name).ok_or_else(|| format!("vfx layer `{name}` is missing"))?;
            self.push(&name, &bytes)?;
        }
        Ok(self)
    }

    /// No layers yet: [`Layers::push`] each in turn (a client decoding one a frame).
    pub fn empty() -> Layers {
        Layers { size: 0, texels: Vec::new(), blocks: Vec::new() }
    }

    /// Layer file `file` (a PNG's `bytes`, or a `.bc7` file's) read after those before it: it
    /// must be as many texels square as they are.
    pub fn push(&mut self, file: &str, bytes: &[u8]) -> Result<(), String> {
        let side = match Decoded::of(file, bytes)? {
            Decoded::Rgba8 { side, texels } => {
                self.texels.push(texels);
                side
            }
            Decoded::Bc7 { side, levels } => {
                self.blocks.push(levels);
                side
            }
        };
        if self.size != 0 && side != self.size {
            return Err(format!("vfx layer `{file}` is {side} texels square, the others {}", self.size));
        }
        self.size = side;
        Ok(())
    }

    /// These layers, with `library`'s books and ramps, made `renderer`'s VFX library: the BC7
    /// blocks where it decodes BC7 and they are here, else the texels.
    pub fn upload(&self, library: &Library, renderer: &mut integra_render::Renderer) {
        let ramps: Vec<_> = library.ramps.iter().map(|r| r.1).collect();
        let bc7 = !self.blocks.is_empty() && renderer.compressed_formats().contains(&integra_render::BlockFormat::Bc7);
        let blocks: Vec<Vec<&[u8]>> = self.blocks.iter().map(|l| l.iter().map(Vec::as_slice).collect()).collect();
        let texels: Vec<&[u8]> = self.texels.iter().map(Vec::as_slice).collect();
        let layers = if bc7 { integra_render::VfxLayers::Bc7(&blocks) } else { integra_render::VfxLayers::Rgba8(&texels) };
        renderer.upload_vfx(&integra_render::VfxLibrary { size: self.size, layers, books: &library.books, ramps: &ramps });
    }
}

/// One layer file decoded on its own: a PNG's RGBA8 texels, or a `.bc7` file's mip chain, `side`
/// texels square: what a client that fetches a layer only when something it may play draws from it
/// writes in as it comes (`integra_render::VfxLayers::Resident`, `Renderer::upload_vfx_layer`), and
/// lets go when nothing may any more (`Renderer::release_vfx_layer`).
pub enum Decoded {
    Rgba8 { side: u32, texels: Vec<u8> },
    Bc7 { side: u32, levels: Vec<Vec<u8>> },
}

impl Decoded {
    /// Layer file `file` (a PNG's `bytes`, or a `.bc7` file's).
    pub fn of(file: &str, bytes: &[u8]) -> Result<Decoded, String> {
        if file.ends_with(".bc7") {
            let (side, levels) = parse_bc7(bytes).map_err(|e| format!("vfx layer `{file}`: {e}"))?;
            Ok(Decoded::Bc7 { side, levels })
        } else {
            let (side, texels) = decode_png(bytes).map_err(|e| format!("vfx layer `{file}`: {e}"))?;
            Ok(Decoded::Rgba8 { side, texels })
        }
    }

    pub fn side(&self) -> u32 {
        match self {
            Decoded::Rgba8 { side, .. } | Decoded::Bc7 { side, .. } => *side,
        }
    }
}

/// The layers effect `id` of `library` draws from (indices among its layers, ascending), those of
/// the effects it uses among them: each texture its file worked out names (a material's, a
/// distortion's, a book's: textures are only ever named), with all its layers. A string of the
/// file that happens to be a texture's name too adds that texture: never one too few.
pub fn layers_of(library: &Library, id: crate::library::EffectId) -> Vec<u32> {
    fn strings<'a>(value: &'a serde_json::Value, out: &mut std::collections::BTreeSet<&'a str>) {
        match value {
            serde_json::Value::String(s) => {
                out.insert(s);
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
            serde_json::Value::Object(fields) => fields.values().for_each(|v| strings(v, out)),
            _ => {}
        }
    }
    let mut named = std::collections::BTreeSet::new();
    strings(&library.effect(id).flat, &mut named);
    let mut out: Vec<u32> = library
        .textures
        .iter()
        .filter(|t| named.contains(t.name.as_str()))
        .flat_map(|t| t.layer..t.layer + t.files.len() as u32)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A `.bc7` layer (`integra-assets vfx compress`: `IBC7`, the side and the number of levels as
/// little-endian u32s, then each level's 16-byte blocks, level 0 first): its side and its levels.
fn parse_bc7(bytes: &[u8]) -> Result<(u32, Vec<Vec<u8>>), String> {
    if bytes.len() < 12 || &bytes[..4] != b"IBC7" {
        return Err("not a BC7 layer (no IBC7 header)".into());
    }
    let side = u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes"));
    let count = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes"));
    if !side.is_power_of_two() || side < 4 || count == 0 || (side >> (count - 1)) < 4 {
        return Err(format!("a {side}-texel layer of {count} levels: not one a renderer takes"));
    }
    let mut at = 12;
    let mut levels = Vec::with_capacity(count as usize);
    for k in 0..count {
        let s = (side >> k) as usize;
        let n = (s / 4) * (s / 4) * 16;
        levels.push(bytes.get(at..at + n).ok_or("cut short")?.to_vec());
        at += n;
    }
    Ok((side, levels))
}

/// A square RGBA8 (or RGB8) PNG's side and RGBA texels.
fn decode_png(bytes: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    if info.width != info.height || !info.width.is_power_of_two() {
        return Err(format!("{}×{}: layers are square, a power of two a side", info.width, info.height));
    }
    let n = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer[..n * 4].to_vec(),
        png::ColorType::Rgb => buffer[..n * 3].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::Grayscale => buffer[..n].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buffer[..n * 2].chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        other => return Err(format!("colour type {other:?}")),
    };
    Ok((info.width, rgba))
}
