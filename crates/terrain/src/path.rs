//! A worn trail along the course (`shape.path`): its line follows the course's, offset and
//! meandering ([`crate::course::Ways`]); its height is the ground's along that line, averaged and
//! then kept within a grade, so where the land steps it climbs on a ramp cut into the step above
//! and built out over the one below.
//!
//! The ground is worn to that height across the trail's width and laid back beside it: where the
//! trail lies under the land its cut leans back at `lay` for the first metres and steepens beyond
//! into whatever wall stands there, where it lies over it its bank falls away as gently, and
//! ground already within that is not touched, so a trail is never a slot nor a dam.
//!
//! Its landings are level ground on it (where a game sets camps and sites down): at least their
//! radius round the point they are at, longer along the trail than across, and beyond that as far
//! as noise carries them, at the trail's own mean height there, with what the ground did there
//! still faintly in them. So a landing reads as a piece of the floor that happens to be level.
//!
//! Every sample keeps its distance to the trail's line, which zones and what grows may ask for.
//! Where standing water has come up over a trail, it runs on a causeway ([`raise`]).

use integra_math::ease::smoothstep;

use crate::course::{self, Course, Nearest, Way};
use crate::grid::{Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp, clamp01, derive, lerp, max, min, salt};
use crate::recipe::PathSpec;
use crate::water::Lake;

/// How much longer a landing is along the trail than across it.
const LONG: f32 = 1.3;
/// How far noise carries a landing's edge beyond its radius, as a share of it, and how large its
/// bays are, metres.
const UNEVEN: f32 = 0.55;
const BAYS: f32 = 9.0;
/// How much of the ground's unevenness stays in level ground, and how far from it ground is the most
/// uneven rather than a step, metres.
const LEFT: f32 = 0.18;
const LEFT_TO: f32 = 0.8;
/// How far beside a way its banks lie back at `lay` before they steepen, metres, and how fast then.
const LAID: f32 = 7.0;
const STEEPENS: f32 = 0.7;
/// How much of a trail's wear there is in the middle of a landing.
const TRODDEN: f32 = 0.3;
/// How rounded a bank's foot and brow are, metres.
pub(crate) const ROUND: f32 = 0.5;

/// A trail as laid: its line and every sample's nearest point of it, and how far beyond its level
/// ground (itself and its landings) every sample lies, metres.
pub struct Laid {
    near: Vec<Nearest>,
    verge: Vec<f32>,
    line: course::Line,
}

/// Lay the path over `ground` along `way`, recording its line and every sample's distance to it in
/// `course`.
pub fn lay(ground: &mut Heightfield, spec: &PathSpec, way: Way, course: &mut Course, seed: u64) -> Laid {
    let frame = ground.frame;
    let Way { line, near, .. } = way;
    let window = (spec.smooth / frame.cell * 0.5).round().max(1.0) as usize;
    let mut height = course::profile(ground, &line, window);
    limit_grade(&mut height, &line.s, spec.grade);

    let landings = Landing::on(&line, spec);
    level(&mut height, &line.s, &landings, spec.grade);

    let bays = Fractal::fbm(derive(seed, salt("landings")) as u32, 3);
    let half = spec.width * 0.5;
    let farthest = landings.iter().fold(0.0f32, |far, l| max(far, l.radius)) * (1.0 + UNEVEN) * LONG;
    let mut distance = Grid::new(frame.nx, frame.nz, 0.0f32);
    let mut verge = vec![0.0f32; near.len()];
    for (k, n) in near.iter().enumerate() {
        distance.data[k] = n.distance;
        let mut beyond = n.distance - half;
        // Down to the trail only `cut` where feet have worn it: over a landing they go every way.
        let mut worn = spec.cut * (1.0 - smoothstep(half * 0.5, half + 0.6, n.distance));
        if n.distance < farthest {
            let (i, j) = ground.heights.coords(k);
            let [x, z] = frame.position(i, j);
            for Landing { at, toward: [tx, tz], radius, .. } in &landings {
                let (dx, dz) = (x - at[0], z - at[1]);
                let (along, across) = ((dx * tx + dz * tz) / LONG, dx * tz - dz * tx);
                let d = (along * along + across * across).sqrt();
                if d < radius * (1.0 + UNEVEN) + LAID {
                    let bay = clamp01(0.45 + 0.8 * bays.sample(x / BAYS, z / BAYS));
                    beyond = min(beyond, d - radius * (1.0 + UNEVEN * bay));
                    worn *= lerp(TRODDEN, 1.0, smoothstep(radius * 0.7, radius * 1.4, d));
                }
            }
        }
        verge[k] = beyond;
        let h = ground.heights.data[k];
        let p = line.interpolate(&height, n) - worn;
        ground.heights.data[k] = beside(h, p, beyond, spec);
    }
    course.path_distance = Some(distance);
    course.path = Some(line.clone());
    Laid { near, verge, line }
}

/// Level ground on a trail.
struct Landing {
    at: [f32; 2],
    /// Which way the trail runs there.
    toward: [f32; 2],
    radius: f32,
    /// The arc lengths of the trail it is level between.
    span: [f32; 2],
}

impl Landing {
    /// The landings of `spec` on its `line`, in the order they lie along it.
    fn on(line: &course::Line, spec: &PathSpec) -> Vec<Landing> {
        let mut all: Vec<Landing> = spec
            .landings
            .iter()
            .map(|&[along, radius]| {
                let (at, k) = line.at(along);
                let (s, reach) = (line.s[k], radius * LONG);
                Landing { at, toward: line.tangent(k), radius, span: [s - reach, s + reach] }
            })
            .collect();
        all.sort_by(|a, b| a.span[0].total_cmp(&b.span[0]));
        all
    }
}

/// Bring `height` (a value per point at arc lengths `s`, within `grade` already) level along every
/// landing, at its mean there, and still nowhere steeper than `grade`.
fn level(height: &mut [f32], s: &[f32], landings: &[Landing], grade: f32) {
    let mut levels = Vec::with_capacity(landings.len());
    // How far each lies from the first, from edge to edge of the level ground between.
    let mut apart = Vec::with_capacity(landings.len());
    for (k, l) in landings.iter().enumerate() {
        let (mut sum, mut count) = (0.0f32, 0.0f32);
        for (h, _) in height.iter().zip(s).filter(|&(_, &s)| s >= l.span[0] && s <= l.span[1]) {
            (sum, count) = (sum + h, count + 1.0);
        }
        levels.push(sum / max(count, 1.0));
        apart.push(if k == 0 { 0.0 } else { apart[k - 1] + max(l.span[0] - landings[k - 1].span[1], 0.0) });
    }
    limit_grade(&mut levels, &apart, grade);
    for (l, &level) in landings.iter().zip(&levels) {
        for (h, &s) in height.iter_mut().zip(s) {
            let reach = grade * max(max(l.span[0] - s, s - l.span[1]), 0.0);
            *h = clamp(*h, level - reach, level + reach);
        }
    }
}

/// The ground `h` as a trail at height `p`, `beyond` metres from its level ground, leaves it.
fn beside(h: f32, p: f32, beyond: f32, spec: &PathSpec) -> f32 {
    let off = if beyond <= 0.0 { 0.0 } else { bank(beyond, spec) };
    let over = h - p;
    if off > over.abs() + ROUND {
        return h;
    }
    // Nothing of a step it cuts through: only the ground's own unevenness.
    let uneven = LEFT * over / (1.0 + over * over / (LEFT_TO * LEFT_TO));
    let p = p + uneven * (1.0 - smoothstep(0.0, spec.shoulder, beyond));
    let round = min(ROUND, off);
    soft_max(soft_min(h, p + off, round), p - off, round)
}

/// How far from a trail's height the ground may be `beyond` metres from it.
fn bank(beyond: f32, spec: &PathSpec) -> f32 {
    laid_back(beyond, spec.lay, spec.shoulder)
}

/// How high a bank stands `off` metres from its foot: laid back at `lay` for its first metres, its
/// foot rounded over `round`, then the steeper the farther, sooner the steeper it lay.
pub(crate) fn laid_back(off: f32, lay: f32, round: f32) -> f32 {
    let steeper = max(off - LAID, 0.0);
    lay * off * off / (off + round) + STEEPENS * lay * lay * steeper * steeper
}

/// The lesser of two heights, and the greater, their meeting rounded over `round` metres.
pub(crate) fn soft_min(a: f32, b: f32, round: f32) -> f32 {
    let apart = max(round - (a - b).abs(), 0.0);
    if apart > 0.0 { min(a, b) - apart * apart / (4.0 * round) } else { min(a, b) }
}

pub(crate) fn soft_max(a: f32, b: f32, round: f32) -> f32 {
    let apart = max(round - (a - b).abs(), 0.0);
    if apart > 0.0 { max(a, b) + apart * apart / (4.0 * round) } else { max(a, b) }
}

/// How far over the water a causeway stands, metres, and how steeply its top comes down to the
/// trail either end of it.
const DRY: f32 = 0.3;
const RAMP: f32 = 0.12;

/// Bring a trail up out of the standing water that has settled over it: a causeway [`DRY`] metres
/// over the highest of the `lakes` it wades, its banks into the water as gentle as a trail's own. A
/// river's pools and the streams' (the samples water `runs` over) a trail fords. Whether it had to anywhere.
pub fn raise(
    ground: &mut Heightfield,
    laid: &Laid,
    spec: &PathSpec,
    lake: &mut Grid<u16>,
    lakes: &[Lake],
    runs: &dyn Fn(usize) -> bool,
) -> bool {
    const NONE: f32 = -1e9;
    let mut top = vec![NONE; laid.line.points.len()];
    for (k, ((n, &beyond), &l)) in laid.near.iter().zip(&laid.verge).zip(&lake.data).enumerate() {
        if l != 0 && beyond < 0.5 && !runs(k) {
            let level = lakes[l as usize - 1].level + DRY;
            for row in n.index.saturating_sub(2)..(n.index + 4).min(top.len()) {
                top[row] = max(top[row], level);
            }
        }
    }
    if top.iter().all(|&t| t == NONE) {
        return false;
    }
    let s = &laid.line.s;
    for k in 1..top.len() {
        top[k] = max(top[k], top[k - 1] - RAMP * (s[k] - s[k - 1]));
    }
    for k in (0..top.len() - 1).rev() {
        top[k] = max(top[k], top[k + 1] - RAMP * (s[k + 1] - s[k]));
    }
    for (k, (n, &beyond)) in laid.near.iter().zip(&laid.verge).enumerate() {
        let least = laid.line.interpolate(&top, n);
        let h = ground.heights.data[k];
        let least = if beyond <= 0.0 { least } else { least - bank(beyond, spec) };
        if least > h && !runs(k) {
            ground.heights.data[k] = least;
            let l = lake.data[k];
            if l != 0 && least >= lakes[l as usize - 1].level {
                lake.data[k] = 0;
            }
        }
    }
    true
}

/// Keep `height` (one value per point at arc lengths `s`) within `grade` rise per run: the mean
/// of a forward and a backward pass, each never changing faster than the grade, so a step is
/// climbed on a ramp centred on it.
pub fn limit_grade(height: &mut [f32], s: &[f32], grade: f32) {
    let n = height.len();
    let mut forward = height.to_vec();
    for k in 1..n {
        let reach = grade * (s[k] - s[k - 1]);
        forward[k] = max(forward[k - 1] - reach, min(forward[k - 1] + reach, forward[k]));
    }
    let mut backward = height.to_vec();
    for k in (0..n.saturating_sub(1)).rev() {
        let reach = grade * (s[k + 1] - s[k]);
        backward[k] = max(backward[k + 1] - reach, min(backward[k + 1] + reach, backward[k]));
    }
    for k in 0..n {
        height[k] = (forward[k] + backward[k]) * 0.5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_climbed_on_a_ramp_no_steeper_than_the_grade() {
        let s: Vec<f32> = (0..100).map(|k| k as f32).collect();
        let mut h: Vec<f32> = (0..100).map(|k| if k < 50 { 0.0 } else { 6.0 }).collect();
        limit_grade(&mut h, &s, 0.3);
        for k in 1..100 {
            assert!((h[k] - h[k - 1]).abs() <= 0.3 + 1e-5, "{k}: {} to {}", h[k - 1], h[k]);
        }
        assert!(h[0].abs() < 1e-5 && (h[99] - 6.0).abs() < 1e-5, "it meets the ground away from the step");
        assert!((h[49] + h[50] - 6.0).abs() < 0.31, "the ramp is centred on the step");
    }
}
