//! A shape of one flat colour with hard, straight edges: what a mesh drawn without a surface of its
//! own looks like (a slash as a polygon, a zone as a disc of paint), and what nothing in a world
//! does.

use crate::pixels::{NOBODY, World, at_share, luma};
use crate::rules::Rules;
use crate::take::Picture;

/// Neighbouring pixels no farther apart than this in any channel are of one surface.
const SMOOTH: u8 = 5;
/// The corners of an outline may cut it this many pixels short, and a side shorter than this many
/// says nothing.
const SLACK: f32 = 1.5;
const SIDE: f32 = 22.0;
/// How far past its edge a shape is held against (pixels): past any line drawn along it.
const BEYOND: isize = 8;
/// Round a pixel, clockwise from its left.
const ROUND: [(isize, isize); 8] = [(-1, 0), (-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1)];

/// A flat shape in a picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flat {
    /// Its share of the picture.
    pub share: f32,
    pub colour: [u8; 3],
    /// How hard its edge is: the median step across it, in the channel that steps most.
    pub edge: f32,
    /// How much its light runs from one side of it to the other: between the luma a tenth of it is
    /// under and the one a tenth is over.
    pub spread: u8,
    /// The share of its outline made of long straight sides.
    pub straight: f32,
    pub bounds: [f32; 4],
    /// The guide it is, if most of it is one's.
    pub guide: Option<String>,
    /// Its cells of [`crate::look::SMALL`].
    pub cells: Vec<u16>,
}

/// The flat shapes of `world`, the largest first: each at least `rules.flat_share` of the picture,
/// hard-edged and mostly straight-sided.
pub fn flats(world: &World, picture: &Picture, rules: &Rules) -> Vec<Flat> {
    let (w, h) = (world.width / 2, world.height / 2);
    let mean = |x: usize, y: usize| -> [u8; 3] {
        let at = |dx: usize, dy: usize| world.rgb[(y * 2 + dy) * world.width + x * 2 + dx];
        let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        std::array::from_fn(|k| ((u32::from(a[k]) + u32::from(b[k]) + u32::from(c[k]) + u32::from(d[k])) / 4) as u8)
    };
    let rgb: Vec<[u8; 3]> = (0..w * h).map(|i| mean(i % w, i / w)).collect();
    let step = |a: [u8; 3], b: [u8; 3]| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0);
    // Of one surface with the pixel to its right and the one under it.
    let smooth: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            (x + 1 == w || step(rgb[i], rgb[i + 1]) <= SMOOTH) && (y + 1 == h || step(rgb[i], rgb[i + w]) <= SMOOTH)
        })
        .collect();
    let least = (rules.flat_share[0] * (w * h) as f32) as usize;
    let mut part = vec![0u32; w * h];
    let (mut parts, mut stack, mut out) = (0, Vec::new(), Vec::new());
    for from in 0..w * h {
        if !smooth[from] || part[from] != 0 {
            continue;
        }
        parts += 1;
        part[from] = parts;
        stack.push(from);
        let mut pixels = Vec::new();
        while let Some(i) = stack.pop() {
            pixels.push(i);
            let (x, y) = (i % w, i / w);
            let beside = [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), (y > 0).then(|| i - w), (y + 1 < h).then_some(i + w)];
            for j in beside.into_iter().flatten() {
                if smooth[j] && part[j] == 0 && step(rgb[i], rgb[j]) <= SMOOTH {
                    part[j] = parts;
                    stack.push(j);
                }
            }
        }
        if pixels.len() < least {
            continue;
        }
        let outline = outline(from, w, h, |i| part[i] == parts);
        let frame = |p: [f32; 2]| p[0] < 1.0 || p[1] < 1.0 || p[0] > (w - 2) as f32 || p[1] > (h - 2) as f32;
        let mut steps: Vec<u8> = outline
            .iter()
            .filter(|p| !frame(**p))
            .map(|p| {
                let (x, y) = (p[0] as usize, p[1] as usize);
                let here = rgb[y * w + x];
                let near = |v: usize, most: usize| v.saturating_sub(2)..(v + 3).min(most);
                near(y, h).flat_map(|y| near(x, w).map(move |x| (x, y))).map(|(x, y)| step(here, rgb[y * w + x])).max().unwrap_or(0)
            })
            .collect();
        let edge = f32::from(at_share(&mut steps, 0.5));
        let straight = straight(&outline, frame);
        if edge < rules.flat_edge || straight < rules.flat_straight {
            continue;
        }
        // Filled, not only drawn round: past its edge (and past a line along it) is another colour.
        let mean: [u8; 3] = std::array::from_fn(|k| {
            (pixels.iter().map(|i| u64::from(rgb[*i][k])).sum::<u64>() / pixels.len() as u64) as u8
        });
        let mut beyond: Vec<u8> = Vec::new();
        for p in outline.iter().step_by(2) {
            for (dx, dy) in ROUND {
                let (x, y) = (p[0] as isize + dx * BEYOND, p[1] as isize + dy * BEYOND);
                if x >= 0 && y >= 0 && x < w as isize && y < h as isize {
                    let j = y as usize * w + x as usize;
                    if part[j] != parts {
                        beyond.push(step(mean, rgb[j]));
                    }
                }
            }
        }
        if f32::from(at_share(&mut beyond, 0.4)) < rules.flat_edge {
            continue;
        }
        let mut sum = [0u64; 3];
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        let mut who = [0usize; 256];
        let mut cells = Vec::new();
        for &i in &pixels {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            for k in 0..3 {
                sum[k] += u64::from(rgb[i][k]);
            }
            who[world.who[y * 2 * world.width + x * 2] as usize] += 1;
            let [sw, sh] = crate::look::SMALL;
            cells.push((y * sh / h * sw + x * sw / w) as u16);
        }
        cells.sort_unstable();
        cells.dedup();
        let most = (0..256).max_by_key(|k| who[*k]).filter(|k| *k != NOBODY as usize && who[*k] * 2 > pixels.len());
        let guide = most.and_then(|k| picture.things.get(k - 1)).filter(|t| t.is_guide()).map(|t| t.name.clone());
        // What a blur leaves smooth ends softly: a shape nothing tags has to be cut out hard.
        if guide.is_none() && edge < 2.5 * rules.flat_edge {
            continue;
        }
        let n = pixels.len();
        let mut lumas: Vec<u8> = pixels.iter().map(|i| luma(rgb[*i])).collect();
        let spread = at_share(&mut lumas, 0.9) - at_share(&mut lumas, 0.1);
        out.push(Flat {
            share: n as f32 / (w * h) as f32,
            colour: sum.map(|s| (s / n as u64) as u8),
            edge,
            spread,
            straight,
            bounds: [x0 as f32 / w as f32, y0 as f32 / h as f32, x1 as f32 / w as f32, y1 as f32 / h as f32],
            guide,
            cells,
        });
    }
    out.sort_by(|a, b| b.share.total_cmp(&a.share));
    out
}

/// The outer outline of the part `from` is of (its first pixel, reading row by row), pixel by
/// pixel round it.
fn outline(from: usize, w: usize, h: usize, of: impl Fn(usize) -> bool) -> Vec<[f32; 2]> {
    let on = |x: isize, y: isize| {
        x >= 0 && y >= 0 && x < w as isize && y < h as isize && of(y as usize * w + x as usize)
    };
    let start = ((from % w) as isize, (from / w) as isize);
    let (mut at, mut back) = (start, 0);
    let mut out = vec![[start.0 as f32, start.1 as f32]];
    for _ in 0..4 * (w + h) * 4 {
        let next = (1..=8).map(|k| (back + k) % 8).find(|k| on(at.0 + ROUND[*k].0, at.1 + ROUND[*k].1));
        let Some(way) = next else { break };
        at = (at.0 + ROUND[way].0, at.1 + ROUND[way].1);
        // From the new pixel, round on from the one before it.
        back = (way + 4) % 8;
        if at == start {
            break;
        }
        out.push([at.0 as f32, at.1 as f32]);
    }
    out
}

/// The share of `outline`'s length in long straight sides, what of it runs along the picture's
/// `frame` left out.
fn straight(outline: &[[f32; 2]], frame: impl Fn([f32; 2]) -> bool) -> f32 {
    if outline.len() < 8 {
        return 0.0;
    }
    let length = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let far = (0..outline.len()).max_by(|a, b| length(outline[0], outline[*a]).total_cmp(&length(outline[0], outline[*b])));
    let far = far.unwrap_or(0);
    let mut corners = vec![0];
    let mut stack = vec![(far, outline.len() - 1), (0, far)];
    while let Some((a, b)) = stack.pop() {
        let (p, q) = (outline[a], outline[b]);
        let along = length(p, q).max(1e-6);
        let off = |i: usize| ((q[0] - p[0]) * (outline[i][1] - p[1]) - (q[1] - p[1]) * (outline[i][0] - p[0])).abs() / along;
        match (a + 1..b).max_by(|i, j| off(*i).total_cmp(&off(*j))).filter(|i| off(*i) > SLACK) {
            Some(i) => stack.extend([(i, b), (a, i)]),
            None => corners.push(b),
        }
    }
    let (mut long, mut all) = (0.0, 0.0);
    for side in corners.windows(2) {
        let (p, q) = (outline[side[0]], outline[side[1]]);
        if frame(p) && frame(q) {
            continue;
        }
        let l = length(p, q);
        all += l;
        if l >= SIDE {
            long += l;
        }
    }
    if all > 0.0 { long / all } else { 0.0 }
}
