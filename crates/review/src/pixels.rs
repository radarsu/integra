//! A picture's layers as what is measured: read, made small enough and no smaller, each pixel with
//! who it shows.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use crate::take::{Camera, Picture};

/// No wider than this is a picture measured (a wider one is averaged down by a whole number): a
/// figure a fiftieth of the picture high is still some pixels there.
pub const WIDTH: usize = 640;

/// Who a pixel shows: nobody that is tagged (the land, the sky, an effect), else an index into the
/// picture's `visible`, plus one.
pub type Who = u8;
pub const NOBODY: Who = 0;

/// Pixels either side of a silhouette it is held against what is behind it by.
pub const BESIDE: usize = 5;
/// How wide a gap between two parts of a body (pixels) is taken for its fur.
const FUR: usize = 3;

/// The world as drawn and who each pixel shows.
pub struct World {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<[u8; 3]>,
    pub who: Vec<Who>,
}

/// The interface alone.
pub struct Interface {
    pub alpha: Vec<u8>,
    pub rgb: Vec<[u8; 3]>,
}

/// How bright the eye takes a colour to be, 0..255.
pub fn luma(c: [u8; 3]) -> u8 {
    ((u32::from(c[0]) * 77 + u32::from(c[1]) * 150 + u32::from(c[2]) * 29) >> 8) as u8
}

/// How far a colour is from grey, 0..255.
pub fn chroma(c: [u8; 3]) -> u8 {
    c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0)
}

/// A colour's hue, degrees (0: a grey's too).
pub fn hue(c: [u8; 3]) -> f32 {
    let [r, g, b] = c.map(f32::from);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let spread = most - least;
    if spread <= 0.0 {
        return 0.0;
    }
    let sixth = if most == r {
        ((g - b) / spread).rem_euclid(6.0)
    } else if most == g {
        (b - r) / spread + 2.0
    } else {
        (r - g) / spread + 4.0
    };
    sixth * 60.0
}

/// A PNG of 8 bits a channel: its size and its pixels, RGBA.
fn read(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
    let said = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path).map_err(|e| said(&e))?));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| said(&e))?;
    let size = reader.output_buffer_size().ok_or_else(|| said(&"too large"))?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).map_err(|e| said(&e))?;
    if info.color_type != png::ColorType::Rgba {
        return Err(said(&"not a colour picture"));
    }
    pixels.truncate(info.buffer_size());
    Ok((info.width as usize, info.height as usize, pixels))
}

/// `pixels` (RGBA, `width` wide) `by` times smaller, each the mean of the `by` by `by` it was.
fn smaller(width: usize, height: usize, pixels: &[u8], by: usize) -> (usize, usize, Vec<[u8; 4]>) {
    let four = |i: usize| [pixels[i * 4], pixels[i * 4 + 1], pixels[i * 4 + 2], pixels[i * 4 + 3]];
    if by == 1 {
        return (width, height, (0..width * height).map(four).collect());
    }
    let (w, h) = (width / by, height / by);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for row in 0..by {
                for column in 0..by {
                    let c = four((y * by + row) * width + x * by + column);
                    for k in 0..4 {
                        sum[k] += u32::from(c[k]);
                    }
                }
            }
            out.push(sum.map(|s| (s / (by * by) as u32) as u8));
        }
    }
    (w, h, out)
}

fn three(c: [u8; 4]) -> [u8; 3] {
    [c[0], c[1], c[2]]
}

impl World {
    /// `picture`'s world and tags.
    pub fn read(picture: &Picture) -> Result<World, String> {
        let (width, height, pixels) = read(&picture.world)?;
        let by = width.div_ceil(WIDTH).max(1);
        let (w, h, small) = smaller(width, height, &pixels, by);
        let (tw, th, tags) = read(&picture.tags)?;
        if (tw, th) != (width, height) {
            return Err(format!("{}: not the size of the picture it tags", picture.tags.display()));
        }
        // By colour, as `visible` says each thing is painted; the last looked up is most often the
        // next.
        let painted: Vec<Option<[u8; 3]>> = picture.things.iter().map(|t| t.colour).collect();
        if painted.iter().any(Option::is_none) {
            return Err(format!("frame {}: a thing in `visible` without its `colour`: draw the take again", picture.frame));
        }
        let mut last = ([0u8; 3], NOBODY);
        let mut who = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let i = ((y * by + by / 2) * width + x * by + by / 2) * 4;
                let colour = [tags[i], tags[i + 1], tags[i + 2]];
                if colour != last.0 {
                    let found = painted.iter().position(|p| *p == Some(colour)).filter(|k| *k < 255);
                    last = (colour, found.map_or(NOBODY, |k| k as Who + 1));
                }
                who.push(last.1);
            }
        }
        Ok(World { width: w, height: h, rgb: small.into_iter().map(three).collect(), who })
    }

    pub fn len(&self) -> usize {
        self.rgb.len()
    }

    /// `points` pixels of the measured picture as a share of it.
    pub fn share(&self, points: usize) -> f32 {
        points as f32 / self.len().max(1) as f32
    }
}

impl Interface {
    pub fn read(picture: &Picture) -> Result<Interface, String> {
        let (width, height, pixels) = read(&picture.ui)?;
        let (_, _, small) = smaller(width, height, &pixels, width.div_ceil(WIDTH).max(1));
        Ok(Interface { alpha: small.iter().map(|c| c[3]).collect(), rgb: small.into_iter().map(three).collect() })
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn unit(a: [f32; 3]) -> [f32; 3] {
    let length = dot(a, a).sqrt().max(1e-9);
    a.map(|v| v / length)
}

/// A camera's view of the world: where a point falls in the picture, where a pixel looks.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: [f32; 3],
    pub ahead: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    /// Half the picture's width and height a metre in front of the eye.
    half: [f32; 2],
}

impl View {
    pub fn of(camera: &Camera, aspect: f32) -> View {
        let ahead = unit(sub(camera.target, camera.eye));
        let level = if ahead[1].abs() > 0.9999 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let right = unit(cross(ahead, level));
        let tall = (camera.fov_y * 0.5).tan();
        View { eye: camera.eye, ahead, right, up: cross(right, ahead), half: [tall * aspect, tall] }
    }

    /// Where `point` is in the picture (fractions, y down), if it is in front of the eye.
    pub fn project(&self, point: [f32; 3]) -> Option<[f32; 2]> {
        let to = sub(point, self.eye);
        let depth = dot(to, self.ahead);
        (depth > 0.05).then(|| {
            let (x, y) = (dot(to, self.right) / depth / self.half[0], dot(to, self.up) / depth / self.half[1]);
            [0.5 + 0.5 * x, 0.5 - 0.5 * y]
        })
    }

    /// Which way the pixel at `at` (fractions, y down) looks.
    pub fn toward(&self, at: [f32; 2]) -> [f32; 3] {
        let (x, y) = ((at[0] * 2.0 - 1.0) * self.half[0], (1.0 - at[1] * 2.0) * self.half[1]);
        std::array::from_fn(|k| self.ahead[k] + self.right[k] * x + self.up[k] * y)
    }

    /// The two ways across the eye's line to `on` (unit): to its right, and up.
    pub fn across(&self, on: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        let to = unit(sub(on, self.eye));
        let right = unit(cross(to, self.up));
        (right, cross(right, to))
    }

    /// How far down it looks, degrees.
    pub fn down(&self) -> f32 {
        (-self.ahead[1]).clamp(-1.0, 1.0).asin().to_degrees()
    }
}

/// A yes or no for each pixel of a box of the picture.
pub struct Mask {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub on: Vec<bool>,
}

impl Mask {
    /// Of the pixels of `world` within `bounds` (fractions) and `margin` pixels round them, those
    /// `is` says.
    pub fn of(world: &World, bounds: [f32; 4], margin: usize, is: impl Fn(usize) -> bool) -> Mask {
        let edge = |v: f32, most: usize| ((v.clamp(0.0, 1.0) * most as f32).round() as usize).min(most);
        let (x0, x1) = (edge(bounds[0], world.width).saturating_sub(margin), edge(bounds[2], world.width) + margin);
        let (y0, y1) = (edge(bounds[1], world.height).saturating_sub(margin), edge(bounds[3], world.height) + margin);
        let (x1, y1) = (x1.min(world.width), y1.min(world.height));
        let (width, height) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        let mut on = Vec::with_capacity(width * height);
        for y in y0..y0 + height {
            on.extend((x0..x0 + width).map(|x| is(y * world.width + x)));
        }
        Mask { x: x0, y: y0, width, height, on }
    }

    /// The body `who` within `bounds`, and how many pixels are tagged as it. Fur and hair are strands
    /// nothing tags: what is all but surrounded by its body is its own.
    pub fn body(world: &World, who: Who, bounds: [f32; 4]) -> (Mask, usize) {
        let bare = Mask::of(world, bounds, BESIDE + 2, |i| world.who[i] == who);
        let whole = bare.grown(FUR).within(FUR);
        let nobodys = |i: usize| world.who[(bare.y + i / bare.width) * world.width + bare.x + i % bare.width] == NOBODY;
        let on = (0..bare.on.len()).map(|i| bare.on[i] || whole.on[i] && nobodys(i)).collect();
        let tagged = bare.on.iter().filter(|on| **on).count();
        (Mask { on, ..bare }, tagged)
    }

    /// Whether the pixel (`x`, `y`) of the picture is on.
    pub fn has(&self, x: usize, y: usize) -> bool {
        let (x, y) = (x.wrapping_sub(self.x), y.wrapping_sub(self.y));
        x < self.width && y < self.height && self.on[y * self.width + x]
    }

    /// Everything within `by` pixels of what is on (a square's reach).
    pub fn grown(&self, by: usize) -> Mask {
        let spread = |line: &mut dyn Iterator<Item = bool>, length: usize| -> Vec<bool> {
            let mut sums = Vec::with_capacity(length + 1);
            sums.push(0u32);
            for on in line {
                sums.push(sums[sums.len() - 1] + u32::from(on));
            }
            (0..length).map(|i| sums[(i + by + 1).min(length)] > sums[i.saturating_sub(by)]).collect()
        };
        let mut across = Vec::with_capacity(self.on.len());
        for row in self.on.chunks(self.width.max(1)) {
            across.extend(spread(&mut row.iter().copied(), self.width));
        }
        let mut on = vec![false; self.on.len()];
        for x in 0..self.width {
            let column = spread(&mut (0..self.height).map(|y| across[y * self.width + x]), self.height);
            for (y, value) in column.into_iter().enumerate() {
                on[y * self.width + x] = value;
            }
        }
        Mask { on, ..*self }
    }

    /// What of it is farther than `by` pixels from its edge.
    pub fn within(&self, by: usize) -> Mask {
        let out = Mask { on: self.on.iter().map(|on| !on).collect(), ..*self }.grown(by);
        Mask { on: out.on.iter().map(|on| !on).collect(), ..*self }
    }

    /// The pixels on, as indices into `world`.
    pub fn pixels<'a>(&'a self, world: &'a World) -> impl Iterator<Item = usize> + 'a {
        self.on
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .map(move |(i, _)| (self.y + i / self.width) * world.width + self.x + i % self.width)
    }
}

/// The value `share` (0..1) of the way through `values` sorted; 0 of none.
pub fn at_share(values: &mut [u8], share: f32) -> u8 {
    if values.is_empty() {
        return 0;
    }
    let k = ((values.len() - 1) as f32 * share).round() as usize;
    *values.select_nth_unstable(k).1
}
