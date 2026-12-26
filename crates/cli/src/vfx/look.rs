//! What an effect looks like, in numbers and plain findings: an agent cannot watch motion and
//! judges stills poorly, so every picture `preview` and `compare` render is measured against the
//! **empty stage** from the same camera under the same light, and the effect is what differs.
//!
//! - [`measure`] takes one picture and its empty stage (display-referred RGBA8, as the renderer
//!   hands them) to a [`Look`]: how much of the picture differs at all (`coverage`), how much
//!   differs strongly (the `body`, not its glow on the ground), where and how big, how bright,
//!   how clipped, what colour, how well it stands out, how hard its outline, how grainy.
//! - [`motion`] takes a run of them over time (a film's frames, else a sheet's ages) to a
//!   [`Motion`]: when the body peaks, how fast it comes and goes, whether it pops out, flickers,
//!   whites out, or leaves a faint tail.
//! - [`Report::new`] turns both into [`Finding`]s: each a sentence or two an author acts on, with
//!   the number that raised it and the usual fix. [`drift`] adds what only shows across qualities.
//!
//! Nothing here knows the renderer: pictures in, numbers out (the tests run on small synthetic
//! pictures). Every threshold is a constant below, with what it was calibrated on.

use std::sync::OnceLock;

use serde::Serialize;
use serde_json::{Value, json};

use super::round;
use crate::image::raster::Image;

pub mod beats;

// Every threshold, with what it was calibrated on (software renders of the eight effects of
// Shinobi Society's library at 640x360, and deliberately broken copies of them).

/// A pixel differs **at all** when a channel is this far (of the display's 0..1) from the empty
/// stage, over the renderer's own noise (two empty renders differenced: nothing on lavapipe,
/// where renders are the same to the bit). 5 of 255: under it, banding.
const FAINT: f32 = 0.02;
/// A pixel is of the **body** when a channel is this far from the stage lit by the effect's
/// lights alone. Thin smoke by day stands 0.1 to 0.2 from the ground: at 0.16 a column of it
/// came out in patches, at 0.12 whole.
const BODY: f32 = 0.12;
/// A channel at the top of the display: the tone map (AgX) flattens into it from here.
const TOP: u8 = 250;
/// Every channel this high is white to the eye: the tone map never takes all three to the very
/// top (the heart of a warm flash comes out 253, 244, 229).
const WHITE: u8 = 224;
/// The share of the body left out at each side of its box: sparks and embers thrown far.
const TRIM: f32 = 0.01;
/// The least body (share of the picture) that is something to measure: a few dozen pixels.
const SPECK: f32 = 0.0004;
/// The least coverage that is a remainder still showing.
const TRACE: f32 = 0.002;

/// One frame of the game, seconds: what a pop is measured over where there is no film.
pub const FRAME: f32 = 1.0 / 30.0;
/// A flash is three frames; anything held this long (seconds) is not one.
const SUSTAINED: f32 = 0.15;
/// `whiteout`: this share of the body white, over this share of the picture. The shipped
/// bursts' flashes reach 15 % of the body and 0.4 % of the picture for a frame or two; a flash
/// made 0.7 s long and half as big again, 31 % and 2.9 % for 0.54 s.
const WHITEOUT_SHARE: f32 = 0.2;
const WHITEOUT_AREA: f32 = 0.02;
/// `pink-fire`: a body with this share of saturated warm pixels is fire; its bright part reads
/// pink below this saturation, and it is driven flat into the top of the display where this
/// share of it has a channel there. The shipped fire's bright part keeps 0.47 to 0.54 by day, and
/// (since the night's grade spares bright light and the curve keeps vivid hue) 0.33 to 0.6 by night
/// where it read 0.27 to 0.35 and salmon before; `glow` times ten clips a channel
/// over 24 to 73 % of the body by day, against 13 % at most (one age) as shipped.
const FIRE_SHARE: f32 = 0.05;
const PINK_SATURATION: f32 = 0.45;
const HOT_SHARE: f32 = 0.2;
/// `lost-on-*`: its contrast over one backdrop under this floor, and its body there under this
/// share of its body over the other. A faint glow with nothing under it: 0.7 % of the pictures
/// by day against 8.1 % at night, contrast 0.03; the shipped effect most of glow (the cast)
/// keeps 31 % of its body by day.
const READABLE: f32 = 0.1;
const LOST_RATIO: f32 = 0.25;
/// `pop-out`: this share of the peak body gone in one frame, later than this age (seconds):
/// before it, what goes at once is the flash, which is meant to (28 % of the peak at 0.1 s in
/// the shipped burst). Sprites whose `alpha` ends at 1: all of it; the shipped pops 51 to 79 %;
/// what dies by its curves, 22 % at most.
const POP: f32 = 0.35;
const FLASH: f32 = 0.2;
/// `hard-edge`: a straight cut along the underside this long (pixels, and share of the body's
/// width). A round opaque thing's underside is level over 0.37 of its width at a radius of 40
/// pixels and shorter than this below it; sprites with `soft` 0 standing in the ground, 61
/// pixels and 48 %. Only a cut the soft particles alone make counts ([`cut`]).
const CUT_PIXELS: f32 = 32.0;
const CUT_SHARE: f32 = 0.4;

/// Whether `look` has a straight cut along its underside long enough to be `hard-edge`. Where it
/// has, the picture is measured again with its soft particles alone (`shoot::record`): a body of
/// gas or a mesh resting on the ground meets it in a straight line too, and that is no flaw.
pub fn cut(look: &Look) -> bool {
    look.edge.line_pixels >= CUT_PIXELS && look.edge.line >= CUT_SHARE
}
/// A note that the picture's border cuts it: this share of its outline on the border (the
/// shipped ones: 5 % at most, a serpent's tail leaving the picture).
const FRAMED: f32 = 0.12;
/// `grain`: speckle this share of the body's lightness. The shipped effects stay under 0.025
/// at every quality; no render that is grainy was at hand, so this stands on a made dither.
const GRAIN: f32 = 0.05;
/// `quality-drift`: a lower quality's body under this share of the reference's size, or its
/// light under this share. The shipped ones keep 59 % of their size or more at low, but for the
/// cast (26 % at low, 47 % at medium: its halo is cosmetic).
const DRIFT_SIZE: f32 = 0.55;
const DRIFT_LIGHT: f32 = 0.6;
/// `size-mismatch`: the body's reach under or over these multiples of the file's `size`. Still
/// ones shipped reach 0.64 to 1.87 of theirs. A flying one's `size` is what it hits with, and it
/// is drawn wider than that (the fireball 1.2, the dragon 3 to 5): more is let by.
const SIZE_LEAST: f32 = 0.45;
const SIZE_MOST: f32 = 3.5;
const SIZE_MOST_FLYING: f32 = 6.0;
/// `long-tail`: a faint remainder this long (seconds) and this share of the whole.
const TAIL_SECONDS: f32 = 1.0;
const TAIL_SHARE: f32 = 0.4;

/// `outlined-puff`: this share of the body's outline darker than both what is behind it and its own
/// inside, by this much (of the display's lightness), over an outline this many pixels long. A lit
/// cloud's unlit side is darker than the sky behind it, on one side; a dark rim runs all round.
const OUTLINED: f32 = 0.5;
const RIM_DARK: f32 = 0.035;
const RIM_LEAST: u32 = 60;

/// Whether a dark rim runs round `look` far enough to be `outlined-puff`. Where it does, the picture
/// is measured again with its soft particles alone, as for a [`cut`].
pub fn outlined(look: &Look) -> bool {
    look.edge.dark >= OUTLINED
}
/// `flood`: this share of the picture turned one hue (within this many degrees of the mean of what
/// it adds, and as saturated as this).
const FLOOD: f32 = 0.55;
const FLOOD_HUE: f32 = 25.0;
const FLOOD_SATURATION: f32 = 0.35;
/// `covers-body`: this share of a person standing where it plays hidden (changed by this much of the
/// display's 0..1) for this long (seconds). A blow's flash covers whom it strikes for a frame or two.
const COVERED: f32 = 0.6;
const COVERING: f32 = 0.25;
const COVERED_SECONDS: f32 = 0.35;

/// What sets the masks apart, over the renderer's noise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    pub faint: f32,
    pub body: f32,
}

impl Thresholds {
    /// Over `noise`: the most two renders of the same empty stage differ.
    pub fn over(noise: f32) -> Thresholds {
        let faint = FAINT + 2.0 * noise;
        Thresholds { faint, body: BODY.max(2.0 * faint) }
    }
}

fn linear() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
    })
}

/// A linear value as the display encodes it (sRGB): near how light it looks.
fn encoded(linear: f32) -> f32 {
    if linear <= 0.003_130_8 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
}

/// A linear colour in Oklab: lightness 0..1 and two axes of colour, distances in it near how far
/// apart two colours look.
fn oklab(rgb: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_47 * rgb[0] + 0.536_332_55 * rgb[1] + 0.051_445_995 * rgb[2]).cbrt();
    let m = (0.211_903_5 * rgb[0] + 0.680_699_5 * rgb[1] + 0.107_396_96 * rgb[2]).cbrt();
    let s = (0.088_302_46 * rgb[0] + 0.281_718_85 * rgb[1] + 0.629_978_7 * rgb[2]).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Hue (degrees), saturation and value of a display colour (each channel 0..1).
fn hsv(rgb: [f32; 3]) -> (f32, f32, f32) {
    let (most, least) = (rgb[0].max(rgb[1]).max(rgb[2]), rgb[0].min(rgb[1]).min(rgb[2]));
    let chroma = most - least;
    if chroma <= 1e-6 {
        return (0.0, 0.0, most);
    }
    let hue = if most == rgb[0] {
        ((rgb[1] - rgb[2]) / chroma).rem_euclid(6.0)
    } else if most == rgb[1] {
        (rgb[2] - rgb[0]) / chroma + 2.0
    } else {
        (rgb[0] - rgb[1]) / chroma + 4.0
    };
    (hue * 60.0, chroma / most, most)
}

/// Red through orange to yellow: fire's hues.
fn warm(hue: f32) -> bool {
    !(60.0..335.0).contains(&hue)
}

/// How far a pixel is from the empty stage's: the most of its channels, of the display's 0..1.
fn delta(a: &[u8], b: &[u8]) -> f32 {
    (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0) as f32 / 255.0
}

/// The most any pixel of two pictures differs (two renders of the same stage: its noise).
pub fn differs(a: &Image, b: &Image) -> f32 {
    a.pixels.chunks_exact(4).zip(b.pixels.chunks_exact(4)).map(|(p, q)| delta(p, q)).fold(0.0, f32::max)
}

/// The pixels of `effect`'s body: what differs strongly from the stage `lit` by its lights alone
/// (against the empty stage its light on the ground would be body too, strongly as that differs
/// at night).
pub fn body(effect: &Image, lit: &Image, thresholds: &Thresholds) -> Vec<bool> {
    effect.pixels.chunks_exact(4).zip(lit.pixels.chunks_exact(4)).map(|(p, q)| delta(p, q) > thresholds.body).collect()
}

/// How hard the body's outline is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edge {
    /// The share of the outline where the difference falls from the body's to nothing within
    /// three pixels (an opaque thing's edge, a cut), not a fade.
    pub hard: f32,
    /// The longest straight level run of such a cut along the body's underside, as a share of
    /// the body's width (a sprite cut by the ground), and in pixels.
    pub line: f32,
    pub line_pixels: f32,
    /// The share of the outline on the picture's border (it is cut by the frame).
    pub border: f32,
    /// The share of the outline darker than both what is behind it and the body inside it (0 where
    /// there is too little outline to say): a cut-out's dark rim.
    pub dark: f32,
}

/// One picture's look: what differs from the empty stage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// The share of the picture that differs at all.
    pub coverage: f32,
    /// The share that differs strongly: its body.
    pub body: f32,
    /// The body's box in the picture (left, top, width, height; the outermost [`TRIM`] of it at
    /// each side left out), and that box in metres where the effect is.
    pub bounds: Option<[u32; 4]>,
    pub extent: Option<[f32; 2]>,
    /// How thick the body is from top to bottom where most of it is, metres (the height of the
    /// column the middle pixel of the body stands in): a flying thing's width across its flight,
    /// whatever its trail does to its box.
    pub thick: f32,
    /// The body's luminance (linear light, 1 the display's white): its mean and 99th percentile.
    pub luma: f32,
    pub luma_p99: f32,
    /// The share of the body that is white-out (every channel near the top: white to the eye),
    /// and the share with any channel at the very top.
    pub clipped: f32,
    pub hot: f32,
    /// The colour of the body's bright part (over half its 99th percentile), weighted by
    /// luminance: hue in degrees (none: no body), saturation 0..1.
    pub hue: Option<f32>,
    pub saturation: f32,
    /// The share of the body that is saturated red, orange or yellow: fire's own colours.
    pub fire: f32,
    /// How far the footprint looks from what was behind it (the mean distance in Oklab, lightness
    /// and colour: black to white is 1, orange fire from tan earth of the same lightness about
    /// 0.15), and the footprint's share of the picture (the body, joined with the body over the
    /// other backdrop at the same age where both are shot).
    pub contrast: f32,
    pub footprint: f32,
    pub edge: Edge,
    /// Speckle inside the body, as a share of its lightness: how far the median pixel is from
    /// its neighbours' mean, less what detail a few pixels across accounts for (dither, noise at
    /// the size of a pixel).
    pub grain: f32,
    /// The mean luminance it adds to the whole picture (linear; under 0: it darkens it).
    pub brightness: f32,
    /// The share of the picture it turns one saturated hue.
    pub flood: f32,
    /// The share of a person standing where it plays that it hides (0: round one that flies).
    pub covers: f32,
}

impl Look {
    pub fn json(&self) -> Value {
        json!({
            "coverage": r4(self.coverage),
            "body": { "share": r4(self.body), "box": self.bounds, "extent": self.extent.map(|e| e.map(|v| round(v as f64, 2))), "thick": round(self.thick as f64, 2) },
            "luma": { "mean": r3(self.luma), "p99": r3(self.luma_p99) },
            "clipped": r3(self.clipped),
            "hot": r3(self.hot),
            "hue": self.hue.map(|h| round(h as f64, 0)),
            "saturation": r3(self.saturation),
            "fire": r3(self.fire),
            "contrast": r3(self.contrast),
            "edge": { "hard": r3(self.edge.hard), "line": r3(self.edge.line), "border": r3(self.edge.border), "dark": r3(self.edge.dark) },
            "grain": r3(self.grain),
            "brightness": r4(self.brightness),
            "flood": r3(self.flood),
            "covers": r3(self.covers),
        })
    }
}

fn r3(v: f32) -> f64 {
    round(v as f64, 3)
}

fn r4(v: f32) -> f64 {
    round(v as f64, 4)
}

/// The value `share` of the way up `values` in order (they are reordered).
fn percentile(values: &mut [f32], share: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let k = ((values.len() - 1) as f32 * share).round() as usize;
    *values.select_nth_unstable_by(k, f32::total_cmp).1
}

/// Where the body lies along one axis from its counts in each column (or row): the first and
/// last holding it but for [`TRIM`] of it at each end.
fn span(counts: &[u32], total: u32) -> (u32, u32) {
    let trim = (total as f32 * TRIM) as u32;
    let mut seen = 0;
    let mut first = 0;
    for (i, c) in counts.iter().enumerate() {
        seen += c;
        if seen > trim {
            first = i as u32;
            break;
        }
    }
    seen = 0;
    let mut last = counts.len() as u32 - 1;
    for (i, c) in counts.iter().enumerate().rev() {
        seen += c;
        if seen > trim {
            last = i as u32;
            break;
        }
    }
    (first, last.max(first))
}

/// `effect` measured against the `empty` stage of the same camera and light, and the stage `lit`
/// by its lights alone (what is behind its body). `mask`: its body ([`body`]); `footprint`:
/// where its contrast is taken (its body, joined with its body over another backdrop);
/// `person`: the box whoever stands where it plays fills; `metres`: what a pixel is across, where
/// the effect is.
#[allow(clippy::too_many_arguments)]
pub fn measure(
    effect: &Image,
    empty: &Image,
    lit: &Image,
    mask: &[bool],
    footprint: &[bool],
    person: Option<[u32; 4]>,
    thresholds: &Thresholds,
    metres: f32,
) -> Look {
    let (w, h) = (effect.width as usize, effect.height as usize);
    let n = w * h;
    let table = linear();
    let mut look = Look::default();
    if n == 0 {
        return look;
    }
    // Per pixel: how far it is from the lit stage, and its lightness there and here.
    let mut far = vec![0f32; n];
    let mut lightness = vec![0f32; n];
    let mut change = vec![0f32; n];
    let (mut columns, mut rows) = (vec![0u32; w], vec![0u32; h]);
    let mut lumas = Vec::new();
    let (mut covered, mut clipped, mut hot, mut fire) = (0u32, 0u32, 0u32, 0u32);
    let (mut added, mut contrast, mut under) = (0f64, 0f64, 0u32);
    // What turned colour: each pixel's hue, and their sum on the colour circle.
    let mut turned: Vec<f32> = Vec::new();
    let (mut around, mut hidden) = ([0f32; 2], 0u32);
    let pixels = effect.pixels.chunks_exact(4).zip(empty.pixels.chunks_exact(4)).zip(lit.pixels.chunks_exact(4));
    for (i, ((p, bare), q)) in pixels.enumerate() {
        far[i] = delta(p, q);
        let colour = [table[p[0] as usize], table[p[1] as usize], table[p[2] as usize]];
        let behind = [table[q[0] as usize], table[q[1] as usize], table[q[2] as usize]];
        let here = luminance(colour);
        added += (here - luminance([table[bare[0] as usize], table[bare[1] as usize], table[bare[2] as usize]])) as f64;
        lightness[i] = encoded(here);
        change[i] = lightness[i] - encoded(luminance(behind));
        if footprint[i] {
            let (a, b) = (oklab(colour), oklab(behind));
            contrast += ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt() as f64;
            under += 1;
        }
        if delta(p, bare) > thresholds.faint {
            covered += 1;
        }
        if delta(p, bare) > thresholds.body {
            // The colour it has now beside what was there: grey ground under a blue light.
            let (hue, saturation, _) = hsv([p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]);
            if saturation >= FLOOD_SATURATION {
                turned.push(hue);
                around[0] += hue.to_radians().cos();
                around[1] += hue.to_radians().sin();
            }
        }
        if let Some([x, y, wide, high]) = person {
            let (px, py) = ((i % w) as u32, (i / w) as u32);
            let inside = (x..x + wide).contains(&px) && (y..y + high).contains(&py);
            hidden += (inside && delta(p, q) > COVERING) as u32;
        }
        if mask[i] {
            columns[i % w] += 1;
            rows[i / w] += 1;
            lumas.push(here);
            clipped += p[..3].iter().all(|c| *c >= WHITE) as u32;
            hot += p[..3].iter().any(|c| *c >= TOP) as u32;
            let (hue, saturation, value) = hsv([p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]);
            fire += (saturation >= 0.5 && value >= 0.3 && warm(hue)) as u32;
        }
    }
    let count = lumas.len() as u32;
    if let Some([_, _, wide, high]) = person {
        look.covers = hidden as f32 / (wide * high) as f32;
    }
    let mean = around[1].atan2(around[0]).to_degrees().rem_euclid(360.0);
    let off = |hue: f32| (hue - mean + 540.0).rem_euclid(360.0) - 180.0;
    look.flood = turned.iter().filter(|hue| off(**hue).abs() <= FLOOD_HUE).count() as f32 / n as f32;
    look.coverage = covered as f32 / n as f32;
    look.body = count as f32 / n as f32;
    look.brightness = (added / n as f64) as f32;
    look.footprint = under as f32 / n as f32;
    look.contrast = if under > 0 { (contrast / under as f64) as f32 } else { 0.0 };
    if count == 0 {
        return look;
    }
    let (left, right) = span(&columns, count);
    let (top, bottom) = span(&rows, count);
    let bounds = [left, top, right - left + 1, bottom - top + 1];
    look.bounds = Some(bounds);
    look.extent = Some([bounds[2] as f32 * metres, bounds[3] as f32 * metres]);
    let mut heights = columns.clone();
    heights.sort_unstable();
    let mut below = 0;
    look.thick = heights.iter().find(|c| { below += **c; below * 2 >= count }).map_or(0.0, |c| *c as f32 * metres);
    look.luma = lumas.iter().sum::<f32>() / count as f32;
    look.luma_p99 = percentile(&mut lumas, 0.99);
    look.clipped = clipped as f32 / count as f32;
    look.hot = hot as f32 / count as f32;
    look.fire = fire as f32 / count as f32;

    // The colour of its bright part, in linear light, weighted by luminance.
    let bright = look.luma_p99 * 0.5;
    let mut sum = [0f64; 3];
    for (i, p) in effect.pixels.chunks_exact(4).enumerate() {
        if mask[i] {
            let rgb = [table[p[0] as usize], table[p[1] as usize], table[p[2] as usize]];
            let weight = luminance(rgb);
            if weight >= bright {
                for c in 0..3 {
                    sum[c] += (rgb[c] * weight) as f64;
                }
            }
        }
    }
    let most = sum[0].max(sum[1]).max(sum[2]);
    if most > 0.0 {
        let (hue, saturation, _) = hsv(sum.map(|c| encoded((c / most) as f32)));
        look.hue = Some(hue);
        look.saturation = saturation;
    }

    // Its outline: every step from a body pixel to one that is not, where the body is thick
    // enough to have an edge. Hard where three pixels out nothing differs any more.
    let at = |x: isize, y: isize| (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h).then(|| y as usize * w + x as usize);
    let (mut steps, mut hard, mut border) = (0u32, 0u32, 0u32);
    let (mut rims, mut dark) = (0u32, 0u32);
    let mut cut = vec![false; n];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let i = y as usize * w + x as usize;
            if !mask[i] {
                continue;
            }
            if x == 0 || y == 0 || x as usize == w - 1 || y as usize == h - 1 {
                border += 1;
                continue;
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let Some(out) = at(x + dx, y + dy) else { continue };
                if mask[out] || !at(x - 2 * dx, y - 2 * dy).is_some_and(|inner| mask[inner]) {
                    continue;
                }
                steps += 1;
                // Its rim (the darkest of its outermost three pixels) against its inside, six to nine
                // pixels in, where it is that thick.
                let inward = |k: isize| at(x - k * dx, y - k * dy).filter(|inner| mask[*inner]);
                if let (Some(a), Some(b), Some(c)) = (inward(6), inward(8), inward(9)) {
                    rims += 1;
                    let rim = (0..3).filter_map(inward).map(|k| change[k]).fold(f32::MAX, f32::min);
                    let inside = (change[a] + change[b] + change[c]) / 3.0;
                    dark += (rim < -RIM_DARK && inside - rim > RIM_DARK) as u32;
                }
                if at(x + 3 * dx, y + 3 * dy).is_some_and(|beyond| far[beyond] <= thresholds.body * 0.25) {
                    hard += 1;
                    cut[i] |= (dx, dy) == (0, 1);
                }
            }
        }
    }
    let outline = steps + border;
    if outline > 0 {
        look.edge.hard = hard as f32 / outline as f32;
        look.edge.border = border as f32 / outline as f32;
    }
    if rims >= RIM_LEAST {
        look.edge.dark = dark as f32 / rims as f32;
    }
    // The longest level run of cuts along its underside: within a row either side, over gaps of
    // two pixels.
    let mut longest = 0u32;
    for y in 0..h {
        let (mut run, mut gap) = (0u32, 0u32);
        for x in 0..w {
            let on = (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|row| cut[row * w + x]);
            if on {
                run += gap + 1;
                gap = 0;
                longest = longest.max(run);
            } else if run > 0 && gap < 2 {
                gap += 1;
            } else {
                (run, gap) = (0, 0);
            }
        }
    }
    look.edge.line_pixels = longest as f32;
    look.edge.line = longest as f32 / bounds[2] as f32;

    // Grain: well inside the body (two pixels from its edge: thin cracks and sparks are detail,
    // not grain), how far each pixel's change is from the mean of its four neighbours, beside
    // how far it is from the mean of the four two pixels away. Speckle is as far from both;
    // detail a few pixels across (a crease, a crack) is nearer its neighbours, and is taken off.
    let (mut rough, mut wide) = (Vec::new(), Vec::new());
    let mut light = 0f64;
    for y in 2..h.saturating_sub(2) {
        for x in 2..w.saturating_sub(2) {
            let i = y * w + x;
            if [i, i - 1, i + 1, i - w, i + w, i - 2, i + 2, i - 2 * w, i + 2 * w].iter().all(|k| mask[*k]) {
                rough.push((change[i] - (change[i - 1] + change[i + 1] + change[i - w] + change[i + w]) * 0.25).abs());
                wide.push((change[i] - (change[i - 2] + change[i + 2] + change[i - 2 * w] + change[i + 2 * w]) * 0.25).abs());
                light += lightness[i] as f64;
            }
        }
    }
    // Enough of an inside to speak of: a few dozen pixels, a tenth of the body.
    if rough.len() >= 48 && rough.len() as u32 * 10 >= count {
        let mean = (light / rough.len() as f64) as f32;
        let speckle = (percentile(&mut rough, 0.5) - 0.5 * percentile(&mut wide, 0.5)).max(0.0) * 2.0;
        look.grain = speckle / mean.max(0.05);
    }
    look
}

/// What was measured, to look at: the body as it is, inside its box; what differs faintly at half
/// brightness; the rest dark.
pub fn masked(effect: &Image, empty: &Image, mask: &[bool], thresholds: &Thresholds, look: &Look) -> Image {
    let mut out = effect.clone();
    for ((p, q), body) in out.pixels.chunks_exact_mut(4).zip(empty.pixels.chunks_exact(4)).zip(mask) {
        let keep = if *body { 1.0 } else if delta(p, q) > thresholds.faint { 0.45 } else { 0.15 };
        for c in &mut p[..3] {
            *c = (*c as f32 * keep) as u8;
        }
    }
    if let Some([x, y, w, h]) = look.bounds {
        const BOX: [u8; 4] = [80, 255, 120, 255];
        out.fill([x, y, w, 1], BOX);
        out.fill([x, y + h - 1, w, 1], BOX);
        out.fill([x, y, 1, h], BOX);
        out.fill([x + w - 1, y, 1, h], BOX);
    }
    out
}

/// One picture of a sheet, measured.
pub struct Picture {
    pub age: f32,
    pub backdrop: &'static str,
    pub look: Look,
}

/// An effect over time on one backdrop: a film's frames, else a sheet's ages.
pub struct Series {
    pub backdrop: &'static str,
    /// The film's pictures a second (none: a sheet's ages, further apart and uneven).
    pub film: Option<u32>,
    pub samples: Vec<(f32, Look)>,
    /// Where there is no film: the one-frame drops found between a sheet's ages, each gap the
    /// body falls far over halved down to one frame ([`suspects`]).
    pub pops: Vec<Drop>,
}

/// The gaps between the samples of a sheet's ages (and from the last to `ends`, where nothing is
/// left) over which the body falls by enough of its peak to hide a pop: as (from age, its body,
/// to age, its body), the largest falls first, at most two.
pub fn suspects(samples: &[(f32, Look)], ends: Option<f32>) -> Vec<(f32, f32, f32, f32)> {
    let peak = samples.iter().map(|s| s.1.body).fold(0.0, f32::max);
    if peak < SPECK {
        return Vec::new();
    }
    let mut gaps: Vec<(f32, f32, f32, f32)> = samples.windows(2).map(|w| (w[0].0, w[0].1.body, w[1].0, w[1].1.body)).collect();
    if let (Some(last), Some(end)) = (samples.last(), ends)
        && end > last.0
    {
        gaps.push((last.0, last.1.body, end, 0.0));
    }
    gaps.retain(|g| (g.1 - g.3) / peak >= POP);
    gaps.sort_by(|a, b| (b.1 - b.3).total_cmp(&(a.1 - a.3)));
    gaps.truncate(2);
    gaps
}

/// The body's peak over `samples`, to say a drop as a share of.
pub fn peak(samples: &[(f32, Look)]) -> f32 {
    samples.iter().map(|s| s.1.body).fold(0.0, f32::max)
}

impl Series {
    /// The time one sample stands for: a film's frame (a sheet's age: none, a moment).
    fn step(&self) -> f32 {
        self.film.map_or(0.0, |fps| 1.0 / fps as f32)
    }
}

/// A drop of the body from one frame to the next: the share of the peak gone, when, and the body
/// (shares of the picture) before and after.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drop {
    pub share: f32,
    pub age: f32,
    pub from: f32,
    pub to: f32,
}

/// A run of samples alike: when it starts and how long it holds (a sheet's lone age: no time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub age: f32,
    pub seconds: f32,
    /// The sample of it that shows it most.
    pub worst: usize,
}

/// An effect's look over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    /// The largest body (share of the picture) and its age.
    pub peak: f32,
    pub peak_age: f32,
    /// From its start to 80 % of the peak; from the last time at 80 % down to 10 %.
    pub attack: Option<f32>,
    pub decay: Option<f32>,
    /// The largest one-frame drop of the body after its flash (a film's frames; without one,
    /// what was found between the sheet's ages), and the drop where another effect may take over
    /// from it (as it is let go, or its `duration` ends: by design).
    pub pop: Option<Drop>,
    pub let_go: Option<Drop>,
    /// The mean frame-to-frame turn of the brightness it adds, as a share of the most it adds
    /// (a film only): 0 a steady rise and fall, towards 1 a strobe.
    pub flicker: Option<f32>,
    /// How long a faint difference remains after the body is gone, and when the body went.
    pub tail: Option<f32>,
    pub body_until: Option<f32>,
    /// The longest white-out and the longest stretch of fire reading pink.
    pub whiteout: Option<Run>,
    pub pink: Option<Run>,
    /// The longest it turns the picture one colour, and hides whoever stands in it.
    pub flood: Option<Run>,
    pub covers: Option<Run>,
}

fn white(look: &Look) -> bool {
    look.clipped >= WHITEOUT_SHARE && look.clipped * look.body >= WHITEOUT_AREA
}

/// Fire (enough of it saturated red to yellow) too bright for its ramp: its bright part washed
/// out towards pink, or driven flat into the top of the display.
pub fn pink(look: &Look) -> bool {
    look.body >= SPECK * 10.0 && look.fire >= FIRE_SHARE && look.hue.is_some_and(warm) && (look.saturation < PINK_SATURATION || look.hot >= HOT_SHARE)
}

/// The longest run of consecutive samples `flag` holds for.
fn longest(series: &Series, flag: impl Fn(&Look) -> bool, weight: impl Fn(&Look) -> f32) -> Option<Run> {
    let mut best: Option<Run> = None;
    let mut k = 0;
    let samples = &series.samples;
    while k < samples.len() {
        if !flag(&samples[k].1) {
            k += 1;
            continue;
        }
        let first = k;
        while k < samples.len() && flag(&samples[k].1) {
            k += 1;
        }
        let seconds = samples[k - 1].0 - samples[first].0 + series.step();
        let worst = (first..k).max_by(|a, b| weight(&samples[*a].1).total_cmp(&weight(&samples[*b].1))).unwrap_or(first);
        if best.is_none_or(|b| seconds > b.seconds) {
            best = Some(Run { age: samples[first].0, seconds, worst });
        }
    }
    best
}

/// `series` summed up. `ends`: the age the last of it is gone at (none: it is kept as long as
/// whoever plays it likes); `until`: the age it is let go at.
pub fn motion(series: &Series, ends: Option<f32>, until: Option<f32>) -> Motion {
    let samples = &series.samples;
    let mut motion = Motion {
        whiteout: longest(series, white, |l| l.clipped * l.body),
        pink: longest(series, pink, |l| l.body * (1.0 - l.saturation).max(l.hot)),
        flood: longest(series, |l| l.flood >= FLOOD, |l| l.flood),
        covers: longest(series, |l| l.covers >= COVERED, |l| l.covers),
        ..Motion::default()
    };
    // The first of its largest.
    let Some(top) = (0..samples.len()).rev().max_by(|a, b| samples[*a].1.body.total_cmp(&samples[*b].1.body)) else { return motion };
    let peak = samples[top].1.body;
    if peak < SPECK {
        return motion;
    }
    (motion.peak, motion.peak_age) = (peak, samples[top].0);
    motion.attack = samples.iter().find(|s| s.1.body >= 0.8 * peak).map(|s| s.0);
    let high = samples.iter().rposition(|s| s.1.body >= 0.8 * peak).unwrap_or(top);
    let low = samples[high..].iter().find(|s| s.1.body <= 0.1 * peak).map(|s| s.0).or(ends.filter(|e| *e >= samples[high].0));
    motion.decay = low.map(|age| age - samples[high].0);
    let last = samples.len() - 1;
    // Frame to frame, and from the last frame to nothing where it ends; without a film, the
    // drops found between the sheet's ages.
    let steps: Vec<Drop> = if series.film.is_some() {
        let between = samples.windows(2).map(|w| Drop { share: (w[0].1.body - w[1].1.body) / peak, age: w[1].0, from: w[0].1.body, to: w[1].1.body });
        let end = ends.filter(|e| *e >= samples[last].0).map(|end| Drop { share: samples[last].1.body / peak, age: end, from: samples[last].1.body, to: 0.0 });
        between.chain(end).collect()
    } else {
        series.pops.clone()
    };
    let step = series.film.map_or(FRAME, |fps| 1.0 / fps as f32);
    let released = |d: &Drop| until.is_some_and(|u| u > d.age - step - 1e-4 && u <= d.age + 1e-4);
    let largest = |steps: &mut dyn Iterator<Item = &Drop>| steps.filter(|d| d.share > 0.0).max_by(|a, b| a.share.total_cmp(&b.share)).copied();
    motion.pop = largest(&mut steps.iter().filter(|d| !released(d) && d.age > FLASH));
    motion.let_go = largest(&mut steps.iter().filter(|d| released(d)));
    if series.film.is_some() {
        let most = samples.iter().map(|s| s.1.brightness.abs()).fold(0.0, f32::max);
        if samples.len() >= 3 && most > 1e-4 {
            let turns: f32 = samples.windows(3).map(|w| (w[0].1.brightness - 2.0 * w[1].1.brightness + w[2].1.brightness).abs()).sum();
            motion.flicker = Some(turns / (2.0 * (samples.len() - 2) as f32) / most);
        }
    }
    let gone = samples.iter().rposition(|s| s.1.body > (0.02 * peak).max(SPECK * 0.5)).unwrap_or(top);
    let trace = samples.iter().rposition(|s| s.1.coverage > TRACE).unwrap_or(gone).max(gone);
    motion.body_until = Some(samples[gone].0);
    motion.tail = Some(samples[trace].0 - samples[gone].0);
    motion
}

impl Motion {
    fn json(&self, series: &Series) -> Value {
        let drop = |d: &Drop| json!({ "drop": r3(d.share), "age": r3(d.age), "from": r4(d.from), "to": r4(d.to) });
        let run = |r: &Run| json!({ "age": r3(r.age), "seconds": r3(r.seconds) });
        let mut value = json!({
            "from": if series.film.is_some() { "film" } else { "sheet" },
            "samples": series.samples.len(),
            "peak": { "body": r4(self.peak), "age": r3(self.peak_age) },
            "attack": self.attack.map(r3),
            "decay": self.decay.map(r3),
            "pop": self.pop.as_ref().map(drop),
            "let_go": self.let_go.as_ref().map(drop),
            "flicker": self.flicker.map(r3),
            "tail": self.tail.map(r3),
            "body_until": self.body_until.map(r3),
            "whiteout": self.whiteout.as_ref().map(run),
            "pink": self.pink.as_ref().map(run),
            "flood": self.flood.as_ref().map(run),
            "covers": self.covers.as_ref().map(run),
        });
        if let Some(fps) = series.film {
            value["timeline"] = json!({
                "fps": fps,
                "body": series.samples.iter().map(|s| r4(s.1.body)).collect::<Vec<_>>(),
                "coverage": series.samples.iter().map(|s| r4(s.1.coverage)).collect::<Vec<_>>(),
                "brightness": series.samples.iter().map(|s| r4(s.1.brightness)).collect::<Vec<_>>(),
                "clipped": series.samples.iter().map(|s| r3(s.1.clipped)).collect::<Vec<_>>(),
            });
        }
        value
    }
}

/// Something an author acts on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// `warn`: it looks wrong; `note`: worth a look.
    pub severity: &'static str,
    pub code: &'static str,
    /// `measured`: seen in the pictures rendered; `static`: found from the effect's data alone
    /// (`integra vfx lint`: there whatever is rendered).
    pub source: &'static str,
    pub message: String,
    /// The quality it was measured at (several, where they are merged: those it is this severe
    /// at); `any` for a static one.
    pub quality: String,
    /// Where the same was found only as a note, of one that stands as a warning (`note at low,
    /// medium`); none where it is as severe wherever it was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milder: Option<String>,
    /// The layer a static one is about (none: the effect as a whole).
    pub layer: Option<String>,
    pub backdrop: Option<&'static str>,
    pub age: Option<f64>,
    /// Of one about the effect's visual target (`beat-lost`, `low-lost`: [`beats`]): the beat or
    /// what `low` names, the camera that saw it, the numbers, and the frame.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// Where a finding about an effect's visual target was seen, to look at it again.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Target {
    /// The beat's name, or what `low` names.
    #[serde(rename = "target")]
    pub name: String,
    /// The camera the moment was shot from (its eye, what it looks at, its field of view, in the
    /// stage's metres; and where the frame is cropped from the picture).
    pub camera: Value,
    /// What was measured at that moment.
    pub measured: Value,
    /// The frame, cropped and marked: a PNG next to the report.
    pub frame: Option<String>,
}

/// Whether two findings are the same one (its code, backdrop, layer and target), however
/// severe and at whichever quality: what [`merged`] says once and a comparison holds A's and B's
/// by.
pub fn same(a: &Finding, b: &Finding) -> bool {
    a.code == b.code && a.backdrop == b.backdrop && a.layer == b.layer && a.target.as_ref().map(|t| &t.name) == b.target.as_ref().map(|t| &t.name)
}

/// What the findings of one quality are judged by.
pub struct Context<'a> {
    pub quality: &'a str,
    /// The size its file says it is authored at, as it is played (metres).
    pub size: f32,
    /// Whether its origin flies (its `size` is then its half width across its flight).
    pub moving: bool,
    /// Whether its file says it is meant to hide who stands in it (`Effect::hides`).
    pub hides: bool,
    /// The age another effect may take over from it at: where it is let go (a shot that struck),
    /// else where its `duration` ends (a cast into its release). What goes there goes by design.
    pub until: Option<f32>,
    /// The age the last of it is gone at (none: it is kept as long as its player likes).
    pub ends: Option<f32>,
    /// How long it is looked at.
    pub span: f32,
}

/// How an effect stands over one backdrop, over the sheet's ages: its contrast (each age's
/// weighted by its footprint) and its body's mean share of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub backdrop: &'static str,
    pub contrast: f32,
    pub area: f32,
}

/// One effect's look at one quality: its pictures, its motion over each backdrop, its findings.
pub struct Report {
    pub quality: String,
    thresholds: Thresholds,
    noise: f32,
    pub pictures: Vec<Picture>,
    pub series: Vec<Series>,
    pub motions: Vec<Motion>,
    /// How it stands over each backdrop.
    pub readable: Vec<Stand>,
    /// How far its body reaches (metres), to hold against its file's `size`.
    pub reach: Option<f32>,
    size: f32,
    /// Its body's mean share of the sheet's pictures, and the body's mean luminance over them.
    pub area: f32,
    pub light: f32,
    pub findings: Vec<Finding>,
}

fn percent(share: f32) -> String {
    let p = share * 100.0;
    if p >= 10.0 { format!("{p:.0} %") } else { format!("{p:.1} %") }
}

impl Report {
    pub fn new(context: &Context, thresholds: Thresholds, noise: f32, pictures: Vec<Picture>, series: Vec<Series>) -> Report {
        let motions: Vec<Motion> = series.iter().map(|s| motion(s, context.ends, context.until)).collect();
        let mut backdrops: Vec<&'static str> = Vec::new();
        for p in &pictures {
            if !backdrops.contains(&p.backdrop) {
                backdrops.push(p.backdrop);
            }
        }
        let over = |backdrop: &'static str| pictures.iter().filter(move |p| p.backdrop == backdrop);
        let readable: Vec<Stand> = backdrops
            .iter()
            .map(|b| {
                let weight: f32 = over(b).map(|p| p.look.footprint).sum();
                Stand {
                    backdrop: b,
                    contrast: if weight > 0.0 { over(b).map(|p| p.look.contrast * p.look.footprint).sum::<f32>() / weight } else { 0.0 },
                    area: over(b).map(|p| p.look.body).sum::<f32>() / over(b).count().max(1) as f32,
                }
            })
            .collect();
        let bodied: f32 = pictures.iter().map(|p| p.look.body).sum();
        let area = bodied / pictures.len().max(1) as f32;
        let light = if bodied > 0.0 { pictures.iter().map(|p| p.look.luma * p.look.body).sum::<f32>() / bodied } else { 0.0 };
        // Its reach: a still one's half width when its body is largest; half a flying one's
        // thickness (its width across its flight), the middle of those while it flies.
        let reach = if context.moving {
            let mut halves: Vec<f32> = pictures
                .iter()
                .filter(|p| p.look.body >= SPECK && context.until.is_none_or(|u| p.age <= u))
                .map(|p| p.look.thick * 0.5)
                .collect();
            (!halves.is_empty()).then(|| percentile(&mut halves, 0.5))
        } else {
            pictures
                .iter()
                .filter(|p| p.look.body >= SPECK)
                .max_by(|a, b| a.look.body.total_cmp(&b.look.body))
                .and_then(|p| p.look.extent.map(|e| e[0] * 0.5))
        };
        let mut report = Report {
            quality: context.quality.to_string(),
            thresholds,
            noise,
            pictures,
            series,
            motions,
            readable,
            reach,
            size: context.size,
            area,
            light,
            findings: Vec::new(),
        };
        report.find(context);
        report
    }

    fn finding(&mut self, severity: &'static str, code: &'static str, backdrop: Option<&'static str>, age: Option<f32>, message: String) {
        self.findings.push(Finding { severity, code, source: "measured", message, quality: self.quality.clone(), milder: None, layer: None, backdrop, age: age.map(r3), target: None });
    }

    fn find(&mut self, context: &Context) {
        let backdrops: Vec<&'static str> = self.readable.iter().map(|r| r.backdrop).collect();
        // Nothing there at all.
        let mut shown = Vec::new();
        for backdrop in &backdrops {
            let pictures = self.pictures.iter().filter(|p| p.backdrop == *backdrop).map(|p| &p.look);
            let filmed = self.series.iter().filter(|s| s.backdrop == *backdrop).flat_map(|s| s.samples.iter().map(|s| &s.1));
            let (body, coverage) = pictures.chain(filmed).fold((0f32, 0f32), |(b, c), l| (b.max(l.body), c.max(l.coverage)));
            if body < SPECK {
                let what = if coverage < TRACE {
                    "nothing of it shows at any age".to_string()
                } else {
                    format!("only a faint difference shows (at most {} of the picture, no body)", percent(coverage))
                };
                self.finding(
                    "warn",
                    "empty",
                    Some(backdrop),
                    None,
                    format!(
                        "At {} over the {backdrop} backdrop {what}. Usually every layer that would show is `cosmetic` (left out at low, halved at medium) or too faint: give what a player must see the role `gameplay` or `identity`, and enough `alpha` or `glow`.",
                        context.quality
                    ),
                );
            } else {
                shown.push(*backdrop);
            }
        }
        for k in 0..self.series.len() {
            let backdrop = self.series[k].backdrop;
            if !shown.contains(&backdrop) {
                continue;
            }
            let motion = self.motions[k].clone();
            if let Some(run) = motion.whiteout.filter(|r| r.seconds >= SUSTAINED) {
                let look = &self.series[k].samples[run.worst].1;
                let message = format!(
                    "Over the {backdrop} backdrop {} of its body is clipped to white ({} of the picture) from {:.2} s for {:.2} s: longer than a flash of three frames, it reads as a ball of haze. Shorten or shrink the flash (two or three frames, a little larger than the fire) and lower `glow` and `intensity` of what is stacked there.",
                    percent(look.clipped),
                    percent(look.clipped * look.body),
                    run.age,
                    run.seconds
                );
                self.finding("warn", "whiteout", Some(backdrop), Some(run.age), message);
            }
            if let Some(run) = motion.pink.filter(|r| r.seconds >= SUSTAINED) {
                let (age, look) = &self.series[k].samples[run.worst];
                let hue = look.hue.unwrap_or(0.0);
                let reads = if look.saturation >= PINK_SATURATION {
                    format!("is driven flat into the top of the display ({} of its body has a channel clipped there, its hue {hue:.0}°)", percent(look.hot))
                } else {
                    let name = if look.saturation < 0.2 {
                        "washed out to white"
                    } else if !(12.0..335.0).contains(&hue) {
                        "pink"
                    } else if hue < 24.0 {
                        "salmon"
                    } else {
                        "peach"
                    };
                    format!("reads {name} (hue {hue:.0}°, saturation {:.2}; fire on its ramp keeps a saturation over {PINK_SATURATION})", look.saturation)
                };
                let message = format!(
                    "Over the {backdrop} backdrop the bright part of its fire {reads} at {age:.2} s, and for {:.2} s: too bright for the ramp. Lower `glow` (near 1 is the baked look) or `intensity`; tint stacked additive ribbons (`color`) and give the widest some `opacity`.",
                    run.seconds
                );
                self.finding("warn", "pink-fire", Some(backdrop), Some(*age), message);
            }
            if let Some(run) = motion.flood.filter(|r| r.seconds >= SUSTAINED) {
                let look = &self.series[k].samples[run.worst].1;
                let message = format!(
                    "Over the {backdrop} backdrop it turns {} of the picture one colour from {:.2} s for {:.2} s: a flood, in which nothing else can be read. Light reaches with the square root of its `intensity`: lower it (and `radius`) until it lights the ground a few times the effect's size round it, take its `color` towards white, and let it die within a few frames.",
                    percent(look.flood),
                    run.age,
                    run.seconds
                );
                self.finding("warn", "flood", Some(backdrop), Some(run.age), message);
            }
            if let Some(run) = motion.covers.filter(|r| r.seconds >= COVERED_SECONDS && !context.hides) {
                let look = &self.series[k].samples[run.worst].1;
                let message = format!(
                    "Over the {backdrop} backdrop it hides {} of whoever stands where it plays, from {:.2} s for {:.2} s: a fighter's body and what it does next must be read through every effect. Throw it outward and low (`velocity`, a `ring` shape round the feet), thin what is left at body height (`alpha` under 0.4), and have it gone in a third of a second; if hiding them is what it is for (a smoke grenade), say `\"hides\": true` in the file.",
                    percent(look.covers),
                    run.age,
                    run.seconds
                );
                self.finding("warn", "covers-body", Some(backdrop), Some(run.age), message);
            }
            if let Some(pop) = motion.pop.filter(|p| p.share >= POP) {
                let message = format!(
                    "Over the {backdrop} backdrop {} of its largest body is gone from one frame to the next at {:.2} s (from {} of the picture to {}): it pops out instead of dying. End its `alpha` (and `glow`) curves at 0, give `life` a range so its parts do not all go at once, or eat it away with `erosion` late.",
                    percent(pop.share),
                    pop.age,
                    percent(pop.from),
                    percent(pop.to)
                );
                self.finding("warn", "pop-out", Some(backdrop), Some(pop.age), message);
            }
            if let Some(pop) = motion.let_go.filter(|p| p.share >= POP) {
                let message = format!(
                    "Over the {backdrop} backdrop {} of its largest body goes in one frame at {:.2} s, where it ends or is let go (from {} of the picture to {}). Right where another effect takes over there (a cast into its release, a shot into its impact, what is `held`); if nothing does, it pops out: end its `alpha` curves at 0 or let it live on past its `duration`.",
                    percent(pop.share),
                    pop.age,
                    percent(pop.from),
                    percent(pop.to)
                );
                self.finding("note", "pop-out", Some(backdrop), Some(pop.age), message);
            }
            if let (Some(tail), Some(gone)) = (motion.tail, motion.body_until)
                && tail >= TAIL_SECONDS
                && tail >= TAIL_SHARE * context.span
            {
                let message = format!(
                    "Over the {backdrop} backdrop its body is gone by {gone:.2} s, and a faint remainder lingers {tail:.2} s more ({} of the {:.2} s it is drawn for): cost for next to nothing. Shorten the `life` of what lingers (thin smoke, embers, a light's window) or fade it sooner.",
                    percent(tail / context.span),
                    context.span
                );
                self.finding("note", "long-tail", Some(backdrop), Some(gone), message);
            }
        }
        // Each picture's own: a cut along the ground, the frame cutting it, grain. The worst of
        // each backdrop is named.
        for backdrop in &shown {
            let pictures: Vec<(f32, Look)> =
                self.pictures.iter().filter(|p| p.backdrop == *backdrop && p.look.body >= SPECK * 10.0).map(|p| (p.age, p.look.clone())).collect();
            let worst = |score: &dyn Fn(&Look) -> f32| pictures.iter().max_by(|a, b| score(&a.1).total_cmp(&score(&b.1))).cloned();
            let cut_length = |l: &Look| if cut(l) { l.edge.line_pixels } else { 0.0 };
            if let Some((age, look)) = worst(&cut_length).filter(|(_, l)| cut(l)) {
                let message = format!(
                    "Over the {backdrop} backdrop at {age:.2} s a straight level cut {:.0} pixels long ({} of its body's width) runs along its underside: a sprite cut off by the ground. Give that layer `soft` (the metres it fades over near what is behind it), lift its `offset`, or shrink it where it meets the ground.",
                    look.edge.line_pixels,
                    percent(look.edge.line)
                );
                self.finding("warn", "hard-edge", Some(backdrop), Some(age), message);
            }
            if let Some((age, look)) = worst(&|l| l.edge.dark).filter(|(_, l)| outlined(l)) {
                let message = format!(
                    "Over the {backdrop} backdrop at {age:.2} s {} of its outline is darker than both what is behind it and its own inside: a dark rim drawn round it, which reads as a cut-out. A cloud thins to nothing at its edge: lighten its `color`, lower its `alpha` (0.3 to 0.6, more of them), eat it away from its edges (`erosion`) and use a thin book (`smoke_puff`, `dust_burst`).",
                    percent(look.edge.dark)
                );
                self.finding("warn", "outlined-puff", Some(backdrop), Some(age), message);
            }
            if let Some((age, look)) = worst(&|l| l.edge.border).filter(|(_, l)| l.edge.border >= FRAMED) {
                let message = format!(
                    "Over the {backdrop} backdrop at {age:.2} s {} of its outline lies on the picture's border: the frame cuts it off, and its size and motion here understate it. Pull the camera back (`--distance`) before judging it.",
                    percent(look.edge.border)
                );
                self.finding("note", "cut-by-frame", Some(backdrop), Some(age), message);
            }
            if let Some((age, look)) = worst(&|l| l.grain).filter(|(_, l)| l.grain >= GRAIN) {
                let message = format!(
                    "Over the {backdrop} backdrop at {age:.2} s its body is grainy (grain {:.3}: the median pixel inside it is that share of its lightness away from its neighbours; smooth fire and smoke stay under {GRAIN}): speckle or dither at the size of a pixel. Lower `erosion` where it is thin, use a coarser noise (`tiling`), or fewer, more opaque layers.",
                    look.grain
                );
                self.finding("warn", "grain", Some(backdrop), Some(age), message);
            }
        }
        // Lost against one backdrop where it stands out against the other.
        if let [a, b] = self.readable[..]
            && shown.len() == 2
        {
            for (here, there) in [(a, b), (b, a)] {
                if here.contrast < READABLE && here.area < LOST_RATIO * there.area {
                    let (lost, other) = (here.backdrop, there.backdrop);
                    let (code, fix) = if lost == "bright" {
                        ("lost-on-bright", "It is made of glow, and daylight washes glow out: give it an opaque body under its glow (a smoke or fire layer with `alpha`, a ribbon or mesh `opacity`, dark creases).")
                    } else {
                        ("lost-on-dark", "It is shade without light, and night swallows it: give it light of its own (`glow` through a `ramp`, a `light` layer) or a lighter `color`.")
                    };
                    let message = format!(
                        "Over the {lost} backdrop its body covers {} of the pictures against {} over the {other} one, and where it is it stands {:.3} from what is behind it against {:.3} (lightness and colour; readable from {READABLE}). {fix}",
                        percent(here.area),
                        percent(there.area),
                        here.contrast,
                        there.contrast
                    );
                    self.finding("warn", code, Some(lost), None, message);
                }
            }
        }
        // Its size against what its file says.
        if let Some(reach) = self.reach
            && context.size > 0.0
        {
            let ratio = reach / context.size;
            if !(SIZE_LEAST..=if context.moving { SIZE_MOST_FLYING } else { SIZE_MOST }).contains(&ratio) {
                let what = if context.moving { "half its thickness across its flight" } else { "half the width of its body at its largest" };
                let message = format!(
                    "Its body reaches {reach:.2} m ({what}) where its file says `size` {:.2} m: {ratio:.1} times that. Whoever plays it scales it by `size` (a burst's reach, a shot's half width), so it is drawn that much too {}. Set `size` to what it is authored at, or resize its layers.",
                    context.size,
                    if ratio > 1.0 { "big" } else { "small" }
                );
                self.finding("warn", "size-mismatch", None, None, message);
            }
        }
    }

    /// The report's part: every picture, the motion over each backdrop, what they were held to.
    pub fn json(&self) -> Value {
        json!({
            "thresholds": { "faint": r3(self.thresholds.faint), "body": r3(self.thresholds.body), "noise": r4(self.noise) },
            "pictures": self.pictures.iter().map(|p| {
                let mut value = p.look.json();
                value["age"] = json!(r3(p.age));
                value["backdrop"] = json!(p.backdrop);
                value
            }).collect::<Vec<_>>(),
            "motion": self.series.iter().zip(&self.motions).map(|(s, m)| (s.backdrop.to_string(), m.json(s))).collect::<serde_json::Map<_, _>>(),
            "readable": self.readable.iter().map(|s| (s.backdrop.to_string(), json!({ "contrast": r3(s.contrast), "area": r4(s.area) }))).collect::<serde_json::Map<_, _>>(),
            "reach": self.reach.map(|reach| json!({ "measured": round(reach as f64, 2), "size": round(self.size as f64, 2), "ratio": round((reach / self.size.max(1e-6)) as f64, 2) })),
            "area": r4(self.area),
            "light": r3(self.light),
        })
    }

    /// The motion's numbers alone (no pictures, no timeline): what a comparison takes the
    /// difference of.
    pub fn numbers(&self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        for (series, motion) in self.series.iter().zip(&self.motions) {
            map.insert(
                series.backdrop.to_string(),
                json!({
                    "peak": r4(motion.peak),
                    "peak_age": r3(motion.peak_age),
                    "attack": motion.attack.map(r3),
                    "decay": motion.decay.map(r3),
                    "pop": motion.pop.map(|p| r3(p.share)),
                    "flicker": motion.flicker.map(r3),
                    "tail": motion.tail.map(r3),
                    "whiteout": r3(motion.whiteout.map_or(0.0, |r| r.seconds)),
                    "contrast": r3(self.readable.iter().find(|r| r.backdrop == series.backdrop).map_or(0.0, |r| r.contrast)),
                }),
            );
        }
        map.insert("area".into(), json!(r4(self.area)));
        map.insert("light".into(), json!(r3(self.light)));
        map.insert("reach".into(), json!(self.reach.map(|r| round(r as f64, 2))));
        map
    }

    /// A line a backdrop: what it looks like, to read at a glance.
    pub fn lines(&self) -> Vec<String> {
        let seconds = |v: Option<f32>| v.map_or("-".to_string(), |v| format!("{v:.2} s"));
        self.series
            .iter()
            .zip(&self.motions)
            .map(|(series, motion)| {
                let head = format!("{} {}", self.quality, series.backdrop);
                if motion.peak < SPECK {
                    return format!("{head}: no body at any age");
                }
                let top = series.samples.iter().rev().map(|s| &s.1).max_by(|a, b| a.body.total_cmp(&b.body));
                let at_peak = top.map_or(String::new(), |l| {
                    format!(
                        "; at its peak {}luma {:.2} (p99 {:.2}), clipped {}, hue {}, saturation {:.2}, contrast {:.2}, hard edge {}, grain {:.3}",
                        l.extent.map_or(String::new(), |e| format!("{:.1} x {:.1} m, ", e[0], e[1])),
                        l.luma,
                        l.luma_p99,
                        percent(l.clipped),
                        l.hue.map_or("-".to_string(), |h| format!("{h:.0}°")),
                        l.saturation,
                        l.contrast,
                        percent(l.edge.hard),
                        l.grain
                    )
                });
                let drop = motion.pop.map_or("-".to_string(), |p| format!("{} at {:.2} s", percent(p.share), p.age));
                let timing = match (series.film, motion.flicker) {
                    (Some(_), flicker) => format!(", largest one-frame drop {drop}, flicker {}", flicker.map_or("-".to_string(), |f| format!("{f:.2}"))),
                    (None, _) => format!(", largest one-frame drop {drop} (from the sheet's ages: timings to the nearest age, pops looked for between them, no flicker)"),
                };
                format!(
                    "{head}: body peaks at {} of the picture at {:.2} s, attack {}, decay {}, tail {}{timing}{at_peak}",
                    percent(motion.peak),
                    motion.peak_age,
                    seconds(motion.attack),
                    seconds(motion.decay),
                    seconds(motion.tail)
                )
            })
            .collect()
    }
}

/// What only shows across qualities, added to each lower quality's findings: its body far smaller
/// or dimmer than at the reference (`high` if it is among them, else the last).
pub fn drift(reports: &mut [Report]) {
    let Some(reference) = reports.iter().position(|r| r.quality == "high").or(reports.len().checked_sub(1)) else { return };
    let (name, area, light) = (reports[reference].quality.clone(), reports[reference].area, reports[reference].light);
    if area < SPECK {
        return;
    }
    for report in reports[..reference].iter_mut() {
        // One with nothing to show is `empty`, said already.
        if report.area < SPECK * 0.5 {
            continue;
        }
        let (size, lit) = (report.area / area, if light > 0.0 { report.light / light } else { 1.0 });
        if size < DRIFT_SIZE || lit < DRIFT_LIGHT {
            let what = match (size < DRIFT_SIZE, lit < DRIFT_LIGHT) {
                (true, true) => format!("{} the size and {} as bright", percent(size), percent(lit)),
                (true, false) => format!("{} the size", percent(size)),
                _ => format!("{} as bright", percent(lit)),
            };
            let message = format!(
                "At {} its body is {what} as at {name} (it covers {} of the sheet's pictures against {}; luminance {:.2} against {light:.2}): it loses its look at low settings. Move what makes its shape and heat from `cosmetic` (left out at low, halved at medium) to `identity` or `gameplay`, and keep `cosmetic` for richness.",
                report.quality,
                percent(report.area),
                percent(area),
                report.light
            );
            report.finding("warn", "quality-drift", None, None, message);
        }
    }
}

/// Findings of several qualities as one list: one raised alike (its code, its backdrop, its
/// layer) at several is said once, as severely as the most severe of them: in the first's words
/// that is as severe, naming the qualities it is that severe at (`quality`) and, beside them,
/// those that found it only as a note (`milder`). A note at one quality never hides a warning at
/// another. Warnings first.
pub fn merged<'a>(findings: impl Iterator<Item = &'a Finding>) -> Vec<Finding> {
    // `quality` joined to the list `qualities`, once.
    fn listed(qualities: &mut String, quality: &str) {
        for quality in quality.split(", ").filter(|q| !q.is_empty()) {
            if !qualities.split(", ").any(|q| q == quality) {
                if !qualities.is_empty() {
                    qualities.push_str(", ");
                }
                qualities.push_str(quality);
            }
        }
    }
    let warns = |f: &Finding| f.severity == "warn";
    // Each with the qualities that found it less severely than it stands.
    let mut all: Vec<(Finding, String)> = Vec::new();
    for finding in findings {
        match all.iter_mut().find(|(f, _)| same(f, finding)) {
            None => all.push((finding.clone(), String::new())),
            // Raised to a warning: it stands as one, in the words and at the qualities that raised it.
            Some((same, notes)) if warns(finding) && !warns(same) => {
                let noted = std::mem::replace(same, finding.clone());
                listed(notes, &noted.quality);
            }
            Some((same, notes)) if warns(same) && !warns(finding) => listed(notes, &finding.quality),
            Some((same, _)) => listed(&mut same.quality, &finding.quality),
        }
    }
    let mut all: Vec<Finding> = all
        .into_iter()
        .map(|(finding, notes)| Finding { milder: (!notes.is_empty()).then(|| format!("note at {notes}")), ..finding })
        .collect();
    all.sort_by_key(|f| f.severity != "warn");
    all
}

/// How many of `findings` are warnings, and how many notes.
pub fn counts(findings: &[Finding]) -> (usize, usize) {
    let warn = findings.iter().filter(|f| f.severity == "warn").count();
    (warn, findings.len() - warn)
}

/// Whether an effect drawn with `warn` warnings standing and `over` things over its budget
/// passes: whatever was found, unless it is held to the bar (`--strict`), and then only with
/// neither (a note never fails it, as it never fails `lint`).
pub fn passes(warn: usize, over: usize, strict: bool) -> bool {
    !strict || (warn == 0 && over == 0)
}

#[cfg(test)]
mod tests;
