//! RGBA8 pictures in memory: read PNGs (any colour type and depth, read as 8-bit RGBA) and JPEGs,
//! write PNGs, cut, scale, paste and label them. Just what `integra image` needs, with no image
//! library.

use std::path::Path;

use super::font;

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Rows top to bottom, 4 bytes a pixel.
    pub pixels: Vec<u8>,
}

/// A rectangle in pixels: left, top, width, height.
pub type Rect = [u32; 4];

impl Image {
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Image {
        Image { width, height, pixels: fill.repeat((width * height) as usize) }
    }

    /// The PNG or JPEG at `path`.
    pub fn load(path: &Path) -> Result<Image, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.starts_with(&[0xFF, 0xD8]) {
            let image = integra_model::gltf::decode_image(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            return Ok(Image { width: image.width, height: image.height, pixels: image.rgba });
        }
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|e| format!("{}: {e}", path.display()))?;
        let mut buffer = vec![0; reader.output_buffer_size().ok_or_else(|| format!("{}: too big", path.display()))?];
        let info = reader.next_frame(&mut buffer).map_err(|e| format!("{}: {e}", path.display()))?;
        let data = &buffer[..info.buffer_size()];
        let channels = match info.color_type {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => return Err(format!("{}: palette not expanded", path.display())),
        };
        let mut pixels = Vec::with_capacity((info.width * info.height * 4) as usize);
        for y in 0..info.height as usize {
            let row = &data[y * info.line_size..][..info.width as usize * channels];
            for p in row.chunks_exact(channels) {
                pixels.extend_from_slice(&match p {
                    [v] => [*v, *v, *v, 255],
                    [v, a] => [*v, *v, *v, *a],
                    [r, g, b] => [*r, *g, *b, 255],
                    [r, g, b, a] => [*r, *g, *b, *a],
                    _ => unreachable!(),
                });
            }
        }
        Ok(Image { width: info.width, height: info.height, pixels })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        crate::model::write_png(path, self.width, self.height, &self.pixels)
    }

    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }

    pub fn put(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x < self.width && y < self.height {
            let i = ((y * self.width + x) * 4) as usize;
            self.pixels[i..i + 4].copy_from_slice(&rgba);
        }
    }

    /// `rect` clipped to the picture; an error if nothing of it is left.
    pub fn clip(&self, rect: Rect) -> Result<Rect, String> {
        let [x, y, w, h] = rect;
        let (x1, y1) = ((x.saturating_add(w)).min(self.width), (y.saturating_add(h)).min(self.height));
        if x >= x1 || y >= y1 {
            return Err(format!("rect {rect:?} lies outside the {}x{} image", self.width, self.height));
        }
        Ok([x, y, x1 - x, y1 - y])
    }

    pub fn crop(&self, rect: Rect) -> Image {
        let [x, y, w, h] = rect;
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let start = ((row * self.width + x) * 4) as usize;
            pixels.extend_from_slice(&self.pixels[start..start + (w * 4) as usize]);
        }
        Image { width: w, height: h, pixels }
    }

    /// Scaled by `factor`: nearest neighbour (every source pixel a crisp block, for inspecting
    /// pixels) or, `smooth`, bilinear.
    pub fn scaled(&self, factor: f32, smooth: bool) -> Image {
        let width = ((self.width as f32 * factor).round() as u32).max(1);
        let height = ((self.height as f32 * factor).round() as u32).max(1);
        self.resized(width, height, smooth)
    }

    pub fn resized(&self, width: u32, height: u32, smooth: bool) -> Image {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let (sx, sy) = (self.width as f32 / width as f32, self.height as f32 / height as f32);
        let mut out = Image::new(width, height, [0; 4]);
        for y in 0..height {
            for x in 0..width {
                let pixel = if smooth {
                    let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (self.width - 1) as f32);
                    let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (self.height - 1) as f32);
                    let (x0, y0) = (fx as u32, fy as u32);
                    let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
                    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                    let (a, b, c, d) = (self.get(x0, y0), self.get(x1, y0), self.get(x0, y1), self.get(x1, y1));
                    std::array::from_fn(|i| {
                        let top = a[i] as f32 * (1.0 - tx) + b[i] as f32 * tx;
                        let bottom = c[i] as f32 * (1.0 - tx) + d[i] as f32 * tx;
                        (top * (1.0 - ty) + bottom * ty).round() as u8
                    })
                } else {
                    let px = ((x as f32 * sx) as u32).min(self.width - 1);
                    let py = ((y as f32 * sy) as u32).min(self.height - 1);
                    self.get(px, py)
                };
                out.put(x, y, pixel);
            }
        }
        out
    }

    /// Scaled to fit inside `width` by `height`, its shape kept. One much bigger is halved (each
    /// pixel the mean of four) until it is near, so nothing of it is skipped over.
    pub fn fitted(&self, width: u32, height: u32) -> Image {
        let factor = (width as f32 / self.width as f32).min(height as f32 / self.height as f32);
        let mut image = self.clone();
        let mut left = factor;
        while left <= 0.5 && image.width >= 2 && image.height >= 2 {
            let mut half = Image::new(image.width / 2, image.height / 2, [0; 4]);
            for y in 0..half.height {
                for x in 0..half.width {
                    let four = [image.get(2 * x, 2 * y), image.get(2 * x + 1, 2 * y), image.get(2 * x, 2 * y + 1), image.get(2 * x + 1, 2 * y + 1)];
                    half.put(x, y, std::array::from_fn(|i| ((four.iter().map(|p| p[i] as u32).sum::<u32>() + 2) / 4) as u8));
                }
            }
            image = half;
            left *= 2.0;
        }
        let fit = |side: u32, most: u32| ((side as f32 * factor).round() as u32).clamp(1, most);
        image.resized(fit(self.width, width), fit(self.height, height), true)
    }

    /// Paste `other` with its top-left corner at (`x`, `y`), clipped.
    pub fn blit(&mut self, other: &Image, x: u32, y: u32) {
        let w = other.width.min(self.width.saturating_sub(x));
        for row in 0..other.height.min(self.height.saturating_sub(y)) {
            let src = (row * other.width * 4) as usize;
            let dst = (((y + row) * self.width + x) * 4) as usize;
            self.pixels[dst..dst + (w * 4) as usize].copy_from_slice(&other.pixels[src..src + (w * 4) as usize]);
        }
    }

    pub fn fill(&mut self, rect: Rect, rgba: [u8; 4]) {
        let [x, y, w, h] = rect;
        for py in y..(y + h).min(self.height) {
            for px in x..(x + w).min(self.width) {
                self.put(px, py, rgba);
            }
        }
    }

    /// Draw `text` with the embedded font, each font pixel `scale` pixels square.
    pub fn text(&mut self, x: u32, y: u32, text: &str, scale: u32, rgba: [u8; 4]) {
        for (fx, fy) in font::pixels(text) {
            self.fill([x + fx * scale, y + fy * scale, scale, scale], rgba);
        }
    }
}

/// Font scale and label strip height for labels over cells `width` pixels wide.
pub fn label_metrics(width: u32) -> (u32, u32) {
    let scale = (width / 320).clamp(1, 4).max(if width >= 200 { 2 } else { 1 });
    (scale, font::HEIGHT * scale + 6)
}

/// Pictures in a grid of `columns`, each cell as big as the largest picture (smaller ones
/// centred in theirs), each with its label in a strip above it (none if `labels` is empty).
pub fn grid(images: &[&Image], labels: &[String], columns: u32) -> Image {
    const BACKGROUND: [u8; 4] = [24, 24, 28, 255];
    const GAP: u32 = 4;
    let columns = columns.clamp(1, images.len().max(1) as u32);
    let rows = (images.len() as u32).div_ceil(columns);
    let cell_w = images.iter().map(|i| i.width).max().unwrap_or(1);
    let cell_h = images.iter().map(|i| i.height).max().unwrap_or(1);
    let (scale, strip) = if labels.is_empty() { (1, 0) } else { label_metrics(cell_w) };
    let (pitch_x, pitch_y) = (cell_w + GAP, cell_h + strip + GAP);
    let mut out = Image::new(columns * pitch_x - GAP, rows * pitch_y - GAP, BACKGROUND);
    for (i, image) in images.iter().enumerate() {
        let (cx, cy) = ((i as u32 % columns) * pitch_x, (i as u32 / columns) * pitch_y);
        if let Some(label) = labels.get(i) {
            // Clip the label to the cell: the font is fixed-width.
            let fits = ((cell_w.saturating_sub(8)) / (font::ADVANCE * scale)) as usize;
            let label: String = label.chars().take(fits).collect();
            out.text(cx + 4, cy + 3, &label, scale, [235, 235, 235, 255]);
        }
        out.blit(image, cx + (cell_w - image.width) / 2, cy + strip + (cell_h - image.height) / 2);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_keeps_the_shape_inside_the_cell() {
        // A wide picture, white on its left half and black on its right, far bigger than the cell.
        let mut wide = Image::new(1600, 400, [0, 0, 0, 255]);
        wide.fill([0, 0, 800, 400], [255, 255, 255, 255]);
        let fitted = wide.fitted(640, 360);
        assert_eq!((fitted.width, fitted.height), (640, 160));
        assert_eq!(fitted.get(100, 80), [255, 255, 255, 255]);
        assert_eq!(fitted.get(540, 80), [0, 0, 0, 255]);
        // A tall one is held by the cell's height; a small one is scaled up to it.
        let tall = Image::new(100, 400, [9, 9, 9, 255]).fitted(640, 360);
        assert_eq!((tall.width, tall.height), (90, 360));
        let small = Image::new(64, 36, [9, 9, 9, 255]).fitted(640, 360);
        assert_eq!((small.width, small.height), (640, 360));
    }
}
