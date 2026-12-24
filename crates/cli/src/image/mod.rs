//! `integra image`: look at renders the way an author needs to, without writing a script: cut out
//! a region (by pixels, or by name from the regions file a render writes next to its PNG) and
//! blow it up, lay pictures out in a labelled grid, measure what changed between two renders
//! (and where), put a before and an after side by side with their difference, and count the
//! pixels that betray bugs (pure black where a NaN was drawn, the sentinel magenta of a missing
//! texture). Game-generic: it only reads and writes PNGs. Every subcommand prints JSON, with the
//! paths it wrote.

mod font;
pub mod raster;

use std::path::{Path, PathBuf};

use raster::{Image, Rect};
use serde_json::{Value, json};

use crate::regions;

#[derive(clap::Subcommand)]
pub enum ImageCommand {
    /// Cut a rect or a named region out of a PNG and scale it (nearest neighbour, so pixels stay
    /// pixels; `--smooth` for bilinear).
    Crop {
        image: PathBuf,
        /// x,y,w,h in pixels.
        #[arg(long, value_parser = parse_rect, conflicts_with = "region")]
        rect: Option<Rect>,
        /// A region from the render's `<name>.regions.json`: a cell (`front`, `side/3`), a region
        /// in a cell (`three-quarter/face`, `side/3/feet`), or a region alone on a one-cell sheet.
        #[arg(long, required_unless_present = "rect")]
        region: Option<String>,
        /// The regions file to use instead of the one next to the image.
        #[arg(long)]
        regions: Option<PathBuf>,
        /// Pixels of context to add around the rect.
        #[arg(long, default_value_t = 0)]
        pad: u32,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        #[arg(long)]
        smooth: bool,
        /// Default: next to the image, `<name>.<region>.png` (or `<name>.crop.png`).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Lay PNGs out in a labelled grid; pictures of different sizes are centred in equal cells.
    Montage {
        #[arg(required = true)]
        images: Vec<PathBuf>,
        /// Columns (default: as square a grid as fits).
        #[arg(long)]
        cols: Option<u32>,
        /// Labels, comma-separated (default: the file names).
        #[arg(long, value_delimiter = ',')]
        labels: Vec<String>,
        /// The same named region cut from each image first (each by its own regions file).
        #[arg(long)]
        region: Option<String>,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        #[arg(long)]
        smooth: bool,
        /// Default: next to the first image, `<name>.montage.png`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// What changed between two PNGs: changed-pixel fraction, mean and max channel delta, PSNR,
    /// bounds of the change and of its separate clusters; and a heat map (changes over a dimmed
    /// copy of the first image, yellow to red by size).
    Diff {
        a: PathBuf,
        b: PathBuf,
        /// A pixel has changed when one of its channels differs by more than this (0..255).
        #[arg(long, default_value_t = 0)]
        threshold: u8,
        /// Scale the second image to the first's size instead of failing when they differ.
        #[arg(long)]
        resize: bool,
        /// The heat map (default: next to the first image, `<name>.diff.png`).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// A before/after sheet: the images side by side (or stacked, when wider than tall) with
    /// labels, plus a heat-map panel of what changed from the first to each other one; the diff
    /// numbers are reported too.
    Compare {
        #[arg(required = true, num_args = 2..)]
        images: Vec<PathBuf>,
        /// Labels, comma-separated (default: before,after for two; else the file names).
        #[arg(long, value_delimiter = ',')]
        labels: Vec<String>,
        /// The same named region cut from each image first (each by its own regions file).
        #[arg(long)]
        region: Option<String>,
        #[arg(long, default_value_t = 0)]
        threshold: u8,
        #[arg(long)]
        cols: Option<u32>,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        /// Default: next to the first image, `<name>.compare.png`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Numbers about a PNG (or a rect or region of it): per-channel mean/min/max, a luminance
    /// histogram, pure black / pure white / transparent / sentinel magenta (255,0,255) pixel counts
    /// with their bounds, and the bounds of everything that is not background.
    Stats {
        image: PathBuf,
        #[arg(long, value_parser = parse_rect, conflicts_with = "region")]
        rect: Option<Rect>,
        #[arg(long)]
        region: Option<String>,
        #[arg(long)]
        regions: Option<PathBuf>,
    },
}

fn parse_rect(s: &str) -> Result<Rect, String> {
    let v: Vec<u32> =
        s.split(',').map(|p| p.trim().parse::<u32>()).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    match v[..] {
        [x, y, w, h] if w > 0 && h > 0 => Ok([x, y, w, h]),
        _ => Err(format!("rect {s:?} is not x,y,w,h (w and h above 0)")),
    }
}

pub fn run(command: ImageCommand) -> Result<Value, String> {
    match command {
        ImageCommand::Crop { image, rect, region, regions, pad, scale, smooth, out } => {
            let picture = Image::load(&image)?;
            let (rect, name) = locate(&picture, &image, rect, region.as_deref(), regions.as_deref())?;
            let [x, y, w, h] = rect;
            let wider = |side: u32| side.saturating_add(pad.saturating_mul(2));
            let rect = picture.clip([x.saturating_sub(pad), y.saturating_sub(pad), wider(w), wider(h)])?;
            let tag = name.as_deref().map_or("crop".to_string(), |n| n.replace(['/', ' '], "-"));
            let out = out.unwrap_or_else(|| derived(&image, &tag));
            let cut = picture.crop(rect).scaled(scale_factor(scale)?, smooth);
            cut.save(&out)?;
            Ok(json!({ "out": out.display().to_string(), "image": image.display().to_string(), "region": name,
                       "rect": rect, "scale": scale, "size": [cut.width, cut.height] }))
        }
        ImageCommand::Montage { images, cols, labels, region, scale, smooth, out } => {
            let factor = scale_factor(scale)?;
            let pictures = images
                .iter()
                .map(|p| Ok(part(p, region.as_deref())?.scaled(factor, smooth)))
                .collect::<Result<Vec<_>, String>>()?;
            let labels = if labels.is_empty() { images.iter().map(|p| file_name(p)).collect() } else { labels };
            let cols = cols.unwrap_or_else(|| (pictures.len() as f32).sqrt().ceil() as u32);
            let sheet = raster::grid(&pictures.iter().collect::<Vec<_>>(), &labels, cols);
            let out = out.unwrap_or_else(|| derived(&images[0], "montage"));
            sheet.save(&out)?;
            Ok(json!({ "out": out.display().to_string(), "size": [sheet.width, sheet.height],
                       "images": images.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                       "labels": labels, "cols": cols.clamp(1, pictures.len() as u32) }))
        }
        ImageCommand::Diff { a, b, threshold, resize, out } => {
            let first = Image::load(&a)?;
            let mut second = Image::load(&b)?;
            let resized = (second.width, second.height) != (first.width, first.height);
            if resized {
                if !resize {
                    return Err(format!(
                        "sizes differ: {} is {}x{}, {} is {}x{} (--resize scales the second to the first)",
                        a.display(),
                        first.width,
                        first.height,
                        b.display(),
                        second.width,
                        second.height
                    ));
                }
                second = second.resized(first.width, first.height, true);
            }
            let (stats, heat) = diff(&first, &second, threshold);
            let out = out.unwrap_or_else(|| derived(&a, "diff"));
            heat.save(&out)?;
            let mut value = stats.to_json();
            value["out"] = json!(out.display().to_string());
            value["a"] = json!(a.display().to_string());
            value["b"] = json!(b.display().to_string());
            value["size"] = json!([first.width, first.height]);
            if resized {
                value["resized"] = json!([second.width, second.height]);
            }
            Ok(value)
        }
        ImageCommand::Compare { images, labels, region, threshold, cols, scale, out } => {
            let factor = scale_factor(scale)?;
            let pictures = images.iter().map(|p| part(p, region.as_deref())).collect::<Result<Vec<_>, String>>()?;
            let labels = match labels.len() {
                0 if images.len() == 2 => vec!["before".to_string(), "after".to_string()],
                0 => images.iter().map(|p| file_name(p)).collect(),
                _ => labels,
            };
            let label = |i: usize| labels.get(i).cloned().unwrap_or_else(|| file_name(&images[i]));
            let first = &pictures[0];
            let mut panels = pictures.clone();
            let mut names: Vec<String> = (0..pictures.len()).map(label).collect();
            let mut diffs = Vec::new();
            for (i, other) in pictures.iter().enumerate().skip(1) {
                let resized = (other.width, other.height) != (first.width, first.height);
                let other = other.resized(first.width, first.height, true);
                let (stats, heat) = diff(first, &other, threshold);
                let mut value = stats.to_json();
                value["from"] = json!(label(0));
                value["to"] = json!(label(i));
                if resized {
                    value["resized"] = json!(true);
                }
                diffs.push(value);
                panels.push(heat);
                names.push(format!("diff {} -> {}", label(0), label(i)));
            }
            let panels: Vec<Image> = panels.iter().map(|p| p.scaled(factor, false)).collect();
            let wide = first.width > first.height;
            let cols = cols.unwrap_or(if wide { 1 } else { panels.len() as u32 });
            let sheet = raster::grid(&panels.iter().collect::<Vec<_>>(), &names, cols);
            let out = out.unwrap_or_else(|| derived(&images[0], "compare"));
            sheet.save(&out)?;
            Ok(json!({ "out": out.display().to_string(), "size": [sheet.width, sheet.height],
                       "images": images.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                       "labels": names, "diffs": diffs }))
        }
        ImageCommand::Stats { image, rect, region, regions } => {
            let picture = Image::load(&image)?;
            let (rect, name) = match (rect, region) {
                (None, None) => ([0, 0, picture.width, picture.height], None),
                (rect, region) => locate(&picture, &image, rect, region.as_deref(), regions.as_deref())?,
            };
            let rect = picture.clip(rect)?;
            let mut value = stats(&picture.crop(rect), [rect[0], rect[1]]);
            value["image"] = json!(image.display().to_string());
            value["region"] = json!(name);
            value["rect"] = json!(rect);
            Ok(value)
        }
    }
}

fn scale_factor(scale: f32) -> Result<f32, String> {
    if scale.is_finite() && (0.05..=32.0).contains(&scale) {
        Ok(scale)
    } else {
        Err(format!("--scale {scale}: 0.05..32"))
    }
}

fn file_name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// `<dir>/<stem>.<tag>.png` beside `image`.
fn derived(image: &Path, tag: &str) -> PathBuf {
    image.with_file_name(format!("{}.{tag}.png", file_name(image)))
}

/// The rect to look at: given, or a region from the image's regions file (or `regions`).
fn locate(
    picture: &Image,
    image: &Path,
    rect: Option<Rect>,
    region: Option<&str>,
    regions: Option<&Path>,
) -> Result<(Rect, Option<String>), String> {
    match (rect, region) {
        (Some(rect), _) => Ok((picture.clip(rect)?, None)),
        (None, Some(name)) => {
            let file = regions.map(Path::to_path_buf).unwrap_or_else(|| regions::sidecar(image));
            if !file.exists() {
                return Err(format!(
                    "{} has no regions file ({}): renders by `integra model turnaround` and `model scene` write one; \
                     or give --rect x,y,w,h",
                    image.display(),
                    file.display()
                ));
            }
            let sheet = regions::Sheet::read(&file)?;
            if sheet.size != [picture.width, picture.height] {
                return Err(format!(
                    "{} describes a {}x{} image but {} is {}x{}",
                    file.display(),
                    sheet.size[0],
                    sheet.size[1],
                    image.display(),
                    picture.width,
                    picture.height
                ));
            }
            Ok((sheet.find(name)?, Some(name.to_string())))
        }
        (None, None) => Err("give --rect x,y,w,h or --region NAME".into()),
    }
}

/// An image, or the named region of it.
fn part(path: &Path, region: Option<&str>) -> Result<Image, String> {
    let picture = Image::load(path)?;
    match region {
        None => Ok(picture),
        Some(_) => {
            let (rect, _) = locate(&picture, path, None, region, None)?;
            Ok(picture.crop(rect))
        }
    }
}

/// What [`diff`] measured.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffStats {
    pub pixels: u64,
    pub changed: u64,
    pub threshold: u8,
    /// Mean absolute difference per channel (R, G, B, A), over all pixels.
    pub mean: [f64; 4],
    pub max: u8,
    /// Over RGB; `None` when identical.
    pub psnr: Option<f64>,
    /// Bounds of every changed pixel.
    pub bounds: Option<Rect>,
    /// Separate areas of change (8-connected on a 16-pixel grid), largest first, with their
    /// changed-pixel counts; at most 8.
    pub clusters: Vec<(Rect, u64)>,
}

impl DiffStats {
    pub fn to_json(&self) -> Value {
        let round = |v: f64, digits: i32| (v * 10f64.powi(digits)).round() / 10f64.powi(digits);
        json!({
            "identical": self.max == 0,
            "pixels": self.pixels,
            "threshold": self.threshold,
            "changed": self.changed,
            "changed_fraction": round(self.changed as f64 / self.pixels.max(1) as f64, 6),
            "mean_delta": round(self.mean[..3].iter().sum::<f64>() / 3.0, 4),
            "mean_delta_rgba": self.mean.map(|v| round(v, 4)),
            "max_delta": self.max,
            "psnr_db": self.psnr.map(|v| round(v, 2)),
            "bbox": self.bounds,
            "clusters": self.clusters.iter().map(|(r, n)| json!({ "rect": r, "changed": n })).collect::<Vec<_>>(),
        })
    }
}

const TILE: u32 = 16;

/// Compare two images of the same size: the numbers, and a heat map.
pub fn diff(a: &Image, b: &Image, threshold: u8) -> (DiffStats, Image) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let (w, h) = (a.width, a.height);
    let mut sums = [0u64; 4];
    let mut squares = 0u64;
    let mut max = 0u8;
    let mut deltas = vec![0u8; (w * h) as usize];
    for (i, (p, q)) in a.pixels.as_chunks::<4>().0.iter().zip(b.pixels.as_chunks::<4>().0).enumerate() {
        let mut most = 0;
        for c in 0..4 {
            let d = p[c].abs_diff(q[c]);
            sums[c] += d as u64;
            if c < 3 {
                squares += (d as u64).pow(2);
            }
            most = most.max(d);
        }
        deltas[i] = most;
        max = max.max(most);
    }
    let changed_at = |x: u32, y: u32| deltas[(y * w + x) as usize] > threshold;

    // Clusters: tiles with any change, joined when they touch.
    let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut tiles = vec![(u64::MAX, [u32::MAX, u32::MAX, 0, 0], 0u64); (tw * th) as usize];
    let mut bounds: Option<[u32; 4]> = None;
    let mut changed = 0;
    for y in 0..h {
        for x in 0..w {
            if changed_at(x, y) {
                changed += 1;
                let grow = |b: [u32; 4]| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                bounds = Some(grow(bounds.unwrap_or([x, y, x, y])));
                let t = &mut tiles[((y / TILE) * tw + x / TILE) as usize];
                t.0 = 0;
                t.1 = grow(t.1);
                t.2 += 1;
            }
        }
    }
    let mut clusters = Vec::new();
    for start in 0..tiles.len() {
        if tiles[start].0 != 0 {
            continue;
        }
        let (mut extent, mut count) = ([u32::MAX, u32::MAX, 0, 0], 0);
        let mut stack = vec![start];
        tiles[start].0 = 1;
        while let Some(i) = stack.pop() {
            let (_, b, n) = tiles[i];
            extent = [extent[0].min(b[0]), extent[1].min(b[1]), extent[2].max(b[2]), extent[3].max(b[3])];
            count += n;
            let (tx, ty) = (i as u32 % tw, i as u32 / tw);
            for (dx, dy) in [(-1i32, -1i32), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (nx, ny) = (tx as i32 + dx, ty as i32 + dy);
                if nx >= 0 && ny >= 0 && (nx as u32) < tw && (ny as u32) < th {
                    let j = (ny as u32 * tw + nx as u32) as usize;
                    if tiles[j].0 == 0 {
                        tiles[j].0 = 1;
                        stack.push(j);
                    }
                }
            }
        }
        clusters.push(([extent[0], extent[1], extent[2] - extent[0] + 1, extent[3] - extent[1] + 1], count));
    }
    clusters.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    clusters.truncate(8);

    // The heat map: the first image's luminance, dimmed; changes from yellow (small) to red (the
    // largest).
    let mut heat = Image::new(w, h, [0, 0, 0, 255]);
    for y in 0..h {
        for x in 0..w {
            let p = a.get(x, y);
            let d = deltas[(y * w + x) as usize];
            let rgba = if d > threshold {
                let t = (d as f32 / max.max(1) as f32).sqrt();
                [255, (220.0 * (1.0 - t)) as u8, 0, 255]
            } else {
                let l = (luminance(p) * 0.3 * p[3] as f32 / 255.0) as u8;
                [l, l, l, 255]
            };
            heat.put(x, y, rgba);
        }
    }
    let pixels = (w * h) as u64;
    let mse = squares as f64 / (pixels * 3).max(1) as f64;
    let stats = DiffStats {
        pixels,
        changed,
        threshold,
        mean: sums.map(|s| s as f64 / pixels.max(1) as f64),
        max,
        psnr: (mse > 0.0).then(|| 10.0 * (255.0f64 * 255.0 / mse).log10()),
        bounds: bounds.map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0 + 1, y1 - y0 + 1]),
        clusters,
    };
    (stats, heat)
}

/// Rec. 709 luma of the stored (sRGB) values, 0..255.
fn luminance(p: [u8; 4]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

/// Within `NEAR` of a colour counts as "near" it: rendering (dithering, MSAA, tone mapping)
/// rarely writes the exact value it was given.
const NEAR: u8 = 8;
/// How far a pixel must be from both of its row's edge pixels to count as content.
const CONTENT: u8 = 24;

/// The numbers `image stats` prints; `origin` is where `image` sits in the picture it was cut from
/// (bounds are reported in that picture's pixels).
pub fn stats(image: &Image, origin: [u32; 2]) -> Value {
    let (w, h) = (image.width, image.height);
    let mut channels = [(0u64, 255u8, 0u8); 4];
    let mut histogram = [0u64; 8];
    let mut luma_sum = 0.0f64;
    // Kinds: black, white, transparent, magenta (exact), then near black, near white, near magenta.
    let mut kinds = [(0u64, None::<[u32; 4]>); 7];
    let mut content = (0u64, None::<[u32; 4]>);
    let grow = |b: Option<[u32; 4]>, x: u32, y: u32| {
        Some(b.map_or([x, y, x, y], |b| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]))
    };
    let close = |p: [u8; 4], q: [u8; 3], tolerance: u8| (0..3).all(|c| p[c].abs_diff(q[c]) <= tolerance);
    for y in 0..h {
        // Background is whatever both ends of the row show (a sky's gradient, a floor's horizon).
        let (left, right) = (image.get(0, y), image.get(w - 1, y));
        for x in 0..w {
            let p = image.get(x, y);
            for c in 0..4 {
                let (sum, lo, hi) = &mut channels[c];
                *sum += p[c] as u64;
                *lo = (*lo).min(p[c]);
                *hi = (*hi).max(p[c]);
            }
            let l = luminance(p);
            luma_sum += l as f64;
            histogram[((l / 32.0) as usize).min(7)] += 1;
            let opaque = p[3] > 0;
            let tests = [
                opaque && close(p, [0, 0, 0], 0),
                opaque && close(p, [255, 255, 255], 0),
                p[3] == 0,
                opaque && close(p, [255, 0, 255], 0),
                opaque && close(p, [0, 0, 0], NEAR),
                opaque && close(p, [255, 255, 255], NEAR),
                opaque && close(p, [255, 0, 255], NEAR),
            ];
            for (kind, hit) in kinds.iter_mut().zip(tests) {
                if hit {
                    kind.0 += 1;
                    kind.1 = grow(kind.1, x, y);
                }
            }
            let differs = |q: [u8; 4]| (0..4).any(|c| p[c].abs_diff(q[c]) > CONTENT);
            if differs(left) && differs(right) {
                content.0 += 1;
                content.1 = grow(content.1, x, y);
            }
        }
    }
    let n = (w * h) as u64;
    let rect =
        |b: Option<[u32; 4]>| b.map(|[x0, y0, x1, y1]| [origin[0] + x0, origin[1] + y0, x1 - x0 + 1, y1 - y0 + 1]);
    let fraction = |c: u64| (c as f64 / n.max(1) as f64 * 1e6).round() / 1e6;
    let kind = |i: usize| json!({ "count": kinds[i].0, "fraction": fraction(kinds[i].0), "bbox": rect(kinds[i].1) });
    let channel = |c: usize| {
        let (sum, lo, hi) = channels[c];
        json!({ "mean": (sum as f64 / n.max(1) as f64 * 100.0).round() / 100.0, "min": lo, "max": hi })
    };
    json!({
        "size": [w, h],
        "pixels": n,
        "channels": { "r": channel(0), "g": channel(1), "b": channel(2), "a": channel(3) },
        "luminance": {
            "mean": (luma_sum / n.max(1) as f64 * 100.0).round() / 100.0,
            "histogram": histogram,
            "buckets": "8 of 32 levels each, dark to light (Rec. 709 luma of the stored sRGB values)",
        },
        "black": kind(0),
        "white": kind(1),
        "transparent": kind(2),
        "magenta": kind(3),
        "near": { "within": NEAR, "black": kind(4), "white": kind(5), "magenta": kind(6) },
        "content": { "count": content.0, "fraction": fraction(content.0), "bbox": rect(content.1),
                     "background": "each row's two edge pixels" },
    })
}
