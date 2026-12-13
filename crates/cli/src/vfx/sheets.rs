//! The catalog's pictures (`integra vfx catalog --sheets`): what an author picks a name by.
//!
//! - `catalog.ramps.png`: a swatch of every ramp ([`swatch`]: its colours from 0 to 1, and under
//!   them how bright each is, since a ramp is HDR and its top is far over white);
//! - `catalog.book.<name>.png`: a contact sheet of each flipbook's frames, drawn as its smoke lit
//!   evenly with its hot gas glowing through the `fire` ramp, a liquid book's as water ([`frame`]);
//! - `catalog.masks.png`: every channel of every mask texture, as a material reads it;
//! - `catalog.effects.png`: every effect at the age its body is largest, over the dark backdrop
//!   at `high`, parts first ([`thumbnails`]: the only one the renderer draws).

use std::path::Path;
use std::time::Instant;

use integra_render::VFX_RAMP_WIDTH;
use integra_vfx::{Layers, Library, Texture};
use serde_json::{Value, json};

use super::library::Files;
use super::shoot::Shoot;
use super::stage::{Backdrop, Plan, StageArgs};
use super::{Game, look, round};
use crate::image::raster::{self, Image};

/// What the pictures are laid on.
const DARK: [u8; 4] = [20, 20, 24, 255];

/// Linear light as the display encodes it (sRGB), 0..255.
fn display(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    let encoded = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (encoded * 255.0).round() as u8
}

/// The light a display's 0..255 stands for (sRGB decoded): [`display`] the other way.
fn shown(encoded: u8) -> f32 {
    let c = encoded as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A ramp from 0 (left) to 1 (right), `width` by `height`: its colours (one brighter than white
/// scaled down to it, so its hue shows), and under them a strip of how bright each is against the
/// ramp's brightest (white: its brightest).
pub fn swatch(row: &[[f32; 4]; VFX_RAMP_WIDTH], width: u32, height: u32) -> Image {
    let mut image = Image::new(width, height, DARK);
    let brightest = row.iter().flat_map(|c| [c[0], c[1], c[2]]).fold(1e-6, f32::max);
    let strip = (height / 5).max(1);
    for x in 0..width {
        let at = (x as f32 / (width - 1).max(1) as f32 * (VFX_RAMP_WIDTH - 1) as f32).round() as usize;
        let c = row[at];
        let peak = c[0].max(c[1]).max(c[2]);
        let colour = [display(c[0] / peak.max(1.0)), display(c[1] / peak.max(1.0)), display(c[2] / peak.max(1.0)), 255];
        let light = display(peak / brightest);
        for y in 0..height {
            image.put(x, y, if y + strip < height { colour } else { [light, light, light, 255] });
        }
    }
    image
}

/// Every ramp's swatch under its name and its brightest light.
fn ramps(library: &Library) -> Image {
    let swatches: Vec<Image> = library.ramps.iter().map(|(_, row)| swatch(row, 384, 40)).collect();
    let labels: Vec<String> = library
        .ramps
        .iter()
        .map(|(name, row)| format!("{name}  brightest {:.1}", row.iter().flat_map(|c| [c[0], c[1], c[2]]).fold(0.0, f32::max)))
        .collect();
    raster::grid(&swatches.iter().collect::<Vec<_>>(), &labels, 2)
}

/// Frame `index` of a flipbook (`a`, `b`: its two layers, `size` texels square, `cols` by `rows`
/// frames): its smoke lit evenly from every side over the dark, its hot gas glowing through
/// `ramp`; a liquid book's water (`liquid`) as a pale blue-green body by its thickness, lit by its
/// normal from the upper left, its foam white.
pub fn frame(a: &[u8], b: &[u8], size: u32, cols: u32, rows: u32, index: u32, ramp: &[[f32; 4]; VFX_RAMP_WIDTH], liquid: bool) -> Image {
    let (width, height) = (size / cols.max(1), size / rows.max(1));
    let mut image = Image::new(width, height, DARK);
    let linear = |texel: u8| (texel as f32 / 255.0).powf(2.2);
    let (left, top) = ((index % cols.max(1)) * width, (index / cols.max(1)) * height);
    for y in 0..height {
        for x in 0..width {
            let at = (((top + y) * size + left + x) * 4) as usize;
            let (a, b) = (&a[at..at + 4], &b[at..at + 4]);
            // Layer A: lit from the right, from above, from the left, and its opacity; B: lit from
            // below, and the light its hot gas gives off (`integra_render`'s `vfx.rs`).
            let opacity = a[3] as f32 / 255.0;
            if liquid {
                // Layer A: its normal's x and y, its thickness, its opacity; B: its foam.
                let (nx, ny, thick, foam) = (a[0] as f32 / 127.5 - 1.0, a[1] as f32 / 127.5 - 1.0, a[2] as f32 / 255.0, b[0] as f32 / 255.0);
                let lambert = (0.55 - 0.45 * nx + 0.6 * ny).clamp(0.15, 1.2);
                let body = opacity * (0.25 + 0.75 * thick);
                let water = [0.25, 0.55, 0.6];
                let pixel: [u8; 3] = std::array::from_fn(|c| {
                    let behind = shown(DARK[c]);
                    let clear = behind * (1.0 - body) + water[c] * lambert * body;
                    display(clear * (1.0 - foam * opacity) + 0.85 * lambert * foam * opacity)
                });
                image.put(x, y, [pixel[0], pixel[1], pixel[2], 255]);
                continue;
            }
            let lit = (linear(a[0]) + linear(a[1]) + linear(a[2]) + linear(b[0])) * 0.25;
            let glow = ramp[(linear(b[1]) * (VFX_RAMP_WIDTH - 1) as f32).round() as usize];
            let pixel: [u8; 3] = std::array::from_fn(|c| {
                let behind = shown(DARK[c]);
                // Its glow screened over it, as the renderer lays light over what is behind.
                let smoke = behind * (1.0 - opacity) + lit * opacity;
                display(smoke + (1.0 - (-glow[c]).exp()) * (1.0 - smoke))
            });
            image.put(x, y, [pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    image
}

/// A contact sheet of a flipbook's frames (at most 16 of them, evenly through it).
fn flipbook(library: &Library, layers: &Layers, texture: &Texture, book: u32, ramp: &[[f32; 4]; VFX_RAMP_WIDTH]) -> Image {
    let book = library.books[book as usize];
    let (a, b) = (&layers.texels[texture.layer as usize], &layers.texels[texture.layer as usize + 1]);
    let step = book.frames.div_ceil(16).max(1);
    let shown: Vec<u32> = (0..book.frames).step_by(step as usize).collect();
    let cells: Vec<Image> = shown
        .iter()
        .map(|&k| {
            let cell = frame(a, b, layers.size, book.cols, book.rows, k, ramp, book.liquid);
            if cell.width > 160 { cell.resized(160, 160 * cell.height / cell.width, true) } else { cell }
        })
        .collect();
    let labels: Vec<String> = shown.iter().map(|k| format!("{} {k}/{}", texture.name, book.frames)).collect();
    raster::grid(&cells.iter().collect::<Vec<_>>(), &labels, 8)
}

/// Every channel of every mask texture, as grey.
fn masks(library: &Library, layers: &Layers) -> Option<Image> {
    let mut cells = Vec::new();
    let mut labels = Vec::new();
    for texture in library.textures.iter().filter(|t| t.book.is_none()) {
        let texels = &layers.texels[texture.layer as usize];
        for (channel, name) in texture.channels.iter().enumerate().take(4) {
            let mut image = Image::new(layers.size, layers.size, DARK);
            for (pixel, texel) in image.pixels.chunks_exact_mut(4).zip(texels.chunks_exact(4)) {
                pixel[..3].fill(texel[channel]);
            }
            cells.push(if layers.size > 256 { image.resized(256, 256, true) } else { image });
            labels.push(format!("{}.{name}", texture.name));
        }
    }
    (!cells.is_empty()).then(|| raster::grid(&cells.iter().collect::<Vec<_>>(), &labels, 4))
}

/// Every effect at the age its body is largest (of twelve ages over its life), over the dark
/// backdrop at the game's `high`, parts first: the tiled sheet, what each cell shows, and the
/// adapter that drew them.
fn thumbnails(library: &Library, layers: &Layers, game: &Game) -> Result<(Image, Vec<Value>, String), String> {
    let args = StageArgs { size: (480, 270), backdrop: Backdrop::Dark, frames: 12, ..StageArgs::defaults() };
    let mut order: Vec<&integra_vfx::Effect> = library.effects().map(|(_, effect)| effect).collect();
    order.sort_by_key(|effect| (!effect.part, effect.name.as_str()));
    let (mut cells, mut labels, mut said) = (Vec::new(), Vec::new(), Vec::new());
    let mut adapter = String::new();
    for effect in order {
        let plan = Plan::new(library, std::slice::from_ref(&effect.name), &args, game, &["high"], &effect.name)?;
        let mut shoot = Shoot::new(library, layers, &plan)?;
        let (_, settings, quality) = &plan.qualities[0];
        shoot.quality(*settings, *quality)?;
        let mut best: Option<(f32, f32, Image)> = None;
        for &age in &plan.ages {
            let shot = shoot.shot(&plan.subjects[0], age, Backdrop::Dark)?;
            let body = look::body(&shot.image, &shot.lit, &shoot.thresholds);
            let share = body.iter().filter(|b| **b).count() as f32 / body.len().max(1) as f32;
            if best.as_ref().is_none_or(|(most, ..)| share > *most) {
                best = Some((share, age, shot.image));
            }
        }
        adapter = shoot.finish()?;
        let Some((share, age, image)) = best else { continue };
        labels.push(format!("{}{} {age:.2} s", effect.name, if effect.part { " (part)" } else { "" }));
        said.push(json!({ "effect": effect.name, "part": effect.part, "age": round(age as f64, 3), "body": round(share as f64, 4) }));
        cells.push(image);
    }
    Ok((raster::grid(&cells.iter().collect::<Vec<_>>(), &labels, 4), said, adapter))
}

/// Write the catalog's pictures of `library` (read from `files`) into `out`, and say where each is.
pub fn sheets(files: &Files, library: &Library, game: &Game, out: &Path) -> Result<Value, String> {
    let start = Instant::now();
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let layers = files.layers(library)?;
    let saved = |image: &Image, name: String| -> Result<String, String> {
        let path = out.join(name);
        image.save(&path)?;
        Ok(path.display().to_string())
    };
    let mut written = serde_json::Map::new();
    written.insert("out".into(), json!(out.display().to_string()));
    written.insert("ramps".into(), json!(saved(&ramps(library), "catalog.ramps.png".into())?));
    // A flipbook's hot gas through the ramp fire is made for, where the library has it.
    let glow = library.ramps.iter().find(|(name, _)| name == "fire").or(library.ramps.first());
    let mut books = serde_json::Map::new();
    for texture in &library.textures {
        if let (Some(book), Some((_, ramp))) = (texture.book, glow) {
            let sheet = flipbook(library, &layers, texture, book, ramp);
            books.insert(texture.name.clone(), json!(saved(&sheet, format!("catalog.book.{}.png", texture.name))?));
        }
    }
    written.insert("flipbooks".into(), Value::Object(books));
    written.insert("flipbooks_drawn_with".into(), json!(glow.map(|(name, _)| format!("smoke lit evenly, hot gas through ramp `{name}`"))));
    if let Some(sheet) = masks(library, &layers) {
        written.insert("masks".into(), json!(saved(&sheet, "catalog.masks.png".into())?));
    }
    let (sheet, shown, adapter) = thumbnails(library, &layers, game)?;
    written.insert("effects".into(), json!(saved(&sheet, "catalog.effects.png".into())?));
    written.insert("thumbnails".into(), json!(shown));
    written.insert("adapter".into(), json!(adapter));
    written.insert("ms".into(), json!(round(start.elapsed().as_secs_f64() * 1000.0, 0)));
    Ok(Value::Object(written))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swatch_shows_a_ramp_s_colours_and_how_bright_each_is() {
        // Black, through orange, to yellow six times brighter than white.
        let row = integra_render::vfx_ramp(&[(0.0, [0.0; 3]), (0.5, [1.0, 0.25, 0.0]), (1.0, [6.0, 6.0, 0.0])]);
        let image = swatch(&row, 65, 20);
        assert_eq!(image.get(0, 0), [0, 0, 0, 255]);
        let middle = image.get(32, 0);
        assert!(middle[0] == 255 && middle[1] > 100 && middle[1] < 160 && middle[2] == 0, "orange: {middle:?}");
        // Its top keeps its hue: scaled down to white, not clipped to it.
        assert_eq!(image.get(64, 0), [255, 255, 0, 255]);
        // The strip under it: how bright, against its brightest.
        assert_eq!(image.get(64, 19), [255, 255, 255, 255]);
        assert!(image.get(32, 19)[0] < 130 && image.get(0, 19)[0] == 0, "{:?}", image.get(32, 19));
    }

    #[test]
    fn a_flipbook_s_frame_is_its_cell_of_the_two_layers() {
        // Two frames side by side, 2 texels square each: the first empty, the second opaque smoke
        // lit from every side, glowing nowhere.
        let (size, cols, rows) = (4, 2, 2);
        let mut a = vec![0u8; (size * size * 4) as usize];
        let mut b = vec![0u8; (size * size * 4) as usize];
        for y in 0..2 {
            for x in 2..4 {
                let at = ((y * size + x) * 4) as usize;
                a[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
                b[at] = 255;
            }
        }
        let ramp = integra_render::vfx_ramp(&[(0.0, [0.0; 3]), (1.0, [4.0, 2.0, 0.0])]);
        let empty = frame(&a, &b, size, cols, rows, 0, &ramp, false);
        assert_eq!((empty.width, empty.height), (2, 2));
        assert_eq!(empty.get(0, 0), DARK);
        assert_eq!(frame(&a, &b, size, cols, rows, 1, &ramp, false).get(1, 1), [255, 255, 255, 255]);
        // The same texels read as water: frame 1 (all foam, opaque) is near white; frame 0 (nothing
        // there) is the dark behind it.
        let water = frame(&a, &b, size, cols, rows, 1, &ramp, true).get(1, 1);
        assert!(water[0] > 180 && water[1] > 180, "{water:?}");
        assert_eq!(frame(&a, &b, size, cols, rows, 0, &ramp, true).get(0, 0), DARK);
    }
}
