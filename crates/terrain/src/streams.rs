//! Streams: running water where the land's drainage gathers enough of it, traced down the
//! valleys from the area each place drains and laid into the ground.
//!
//! - **Where.** Water is routed over the ground as it lies (a priority flood: every hollow filled
//!   to where it spills, [`crate::water`]), and a stream runs wherever a place drains at least
//!   `source` m², except across a hollow deeper than `pond` (the stream ends there, in the
//!   still water the water stage will fill it with, and the hollow's outflow starts another).
//! - **Lines.** Every stream follows its water down to the map's edge, a hollow or a larger
//!   stream it joins: at each confluence the branch draining most carries the line on (the main
//!   stem), the others end there. Only the `most` largest by the area they drain at their mouth
//!   are kept, none shorter than `shortest` metres, and their lines are smoothed out of the
//!   grid's steps.
//! - **Water.** As a course's river ([`crate::river`]) the water of each stream lies `sunk` below
//!   the lowest ground upstream of each point (it never climbs), held level in pools, a new one
//!   beginning where that falls `step` below the last: long pools where the land is gentle,
//!   riffles and falls where it is steep. Each pool is a lake of its own
//!   ([`crate::water::hydrology`] adds them), so what stands on, swims in or draws water treats a
//!   stream as any water, and moisture, the zones and the ecology follow its shores.
//! - **Channel.** A stream is `width` wide and its bed `depth` under its water, from its source
//!   to where the most water runs, growing with the square root of the area it drains (as real
//!   channels do with their discharge); its banks are laid just above its water and blended into
//!   the land over `bank` metres, wider where the land stands high over the water or low under it
//!   (a bank or levee never steeper than walkable).
//!
//! The streams are traced on the ground before any is carved, every sample of the map taking
//! the nearest stream's channel, the larger stream's where two are as near.

use integra_math::ease::smoothstep;
use serde::{Deserialize, Serialize};

use crate::grid::{Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp, clamp01, derive, lerp, max, min, salt};
use crate::recipe::Water;
use crate::water::{drainage, fill_and_spill};

/// How far the banks stand above the water, metres.
const FREEBOARD: f32 = 0.2;
/// The most pools all the streams of a map are laid in (each is a lake).
const MOST_POOLS: usize = 4000;
/// The steepest a bank rises from the water to the land beside, rise over run: a bank widens
/// past `bank` where the land stands higher, so it is walked up, not hung on.
const BANK_SLOPE: f32 = 0.5;
/// The widest a bank grows, metres.
const WIDEST_BANK: f32 = 16.0;

/// The recipe's streams (`streams`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Streams {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// Area a place must drain for a stream to run there, m².
    pub source: f32,
    /// Width of a stream at its source and where the most water runs, metres.
    pub width: [f32; 2],
    /// Depth of its bed under its water at its source and where the most water runs, metres.
    pub depth: [f32; 2],
    /// How far its water lies below the lowest ground upstream, metres.
    pub sunk: f32,
    /// Fall from one pool to the next, metres.
    pub step: f32,
    /// Width of the banks blended into the land, metres.
    pub bank: f32,
    /// Depth of a hollow a stream ends in (as still water), metres.
    pub pond: f32,
    /// The shortest stream kept, metres.
    pub shortest: f32,
    /// The most streams kept (the largest by the area they drain at their mouths).
    pub most: u32,
    /// Smoothing passes over the traced lines.
    pub smooth: u32,
    /// `[scale, amount]`: where the ground is flat (a valley floor the water would cross straight,
    /// as the grid's flow does), each stream wanders off its traced line by up to `amount` metres,
    /// in bends about `scale` metres long, as streams meander over their floodplains; none on
    /// slopes, where the valley holds it. A branch's mouth is kept on the stream it joins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meander: Option<[f32; 2]>,
}

impl Default for Streams {
    fn default() -> Self {
        Streams {
            note: None,
            source: 5000.0,
            width: [1.2, 5.0],
            depth: [0.3, 1.0],
            sunk: 0.25,
            step: 0.5,
            bank: 2.0,
            pond: 1.0,
            shortest: 30.0,
            most: 16,
            smooth: 3,
            meander: None,
        }
    }
}

impl Streams {
    /// What is wrong with these streams, if anything (said of its fields, without the recipe's name).
    pub fn validate(&self) -> Result<(), String> {
        for (what, v) in [
            ("source", self.source),
            ("width[0]", self.width[0]),
            ("depth[0]", self.depth[0]),
            ("step", self.step),
            ("bank", self.bank),
            ("pond", self.pond),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("streams.{what} must be positive, is {v}"));
            }
        }
        if !(self.width[1] >= self.width[0] && self.depth[1] >= self.depth[0]) {
            return Err("streams.width and streams.depth must be [source, most], source <= most".into());
        }
        if !(self.sunk.is_finite() && self.sunk >= 0.0 && self.shortest.is_finite() && self.shortest >= 0.0) {
            return Err("streams.sunk and streams.shortest must be finite, >= 0".into());
        }
        if let Some([scale, amount]) = self.meander
            && !(scale.is_finite() && scale > 0.0 && amount.is_finite() && amount >= 0.0)
        {
            return Err(format!("streams.meander must be [scale > 0, amount >= 0], is {:?}", self.meander));
        }
        if self.smooth > 16 {
            return Err(format!("streams.smooth must be at most 16, is {}", self.smooth));
        }
        Ok(())
    }
}

/// The streams laid into a map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Network {
    /// The streams, largest first.
    pub streams: Vec<Stream>,
    /// Per sample: 0, or the index + 1 into `levels` of the pool over it.
    pub pools: Grid<u16>,
    /// Every pool's water level, metres.
    pub levels: Vec<f32>,
}

/// One stream, from its source to its mouth.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    /// Its line, world `(x, z)`.
    pub points: Vec<[f32; 2]>,
    /// The area drained at each point, m².
    pub flow: Vec<f32>,
    /// Its water's level at each point, metres.
    pub surface: Vec<f32>,
    /// Its width at each point, metres.
    pub width: Vec<f32>,
}

impl Network {
    /// Whether a world point lies in a stream's channel (within half its width of its line).
    pub fn in_channel(&self, x: f32, z: f32) -> bool {
        self.streams.iter().any(|s| {
            s.points.windows(2).zip(s.width.windows(2)).any(|(p, w)| {
                let (d, t) = to_segment([x, z], p[0], p[1]);
                d <= 0.5 * lerp(w[0], w[1], t)
            })
        })
    }
}

/// Trace the streams of `ground` and lay them into it.
pub fn lay(ground: &mut Heightfield, spec: &Streams, water: &Water, seed: u64) -> Network {
    let frame = ground.frame;
    let n = frame.nx * frame.nz;
    // The lakes the water stage will keep (streams end at their shores), and through every other
    // hollow, filled to where it spills, the water runs on.
    let (lakes, _, spills) = fill_and_spill(ground, water);
    // A lake risen to its rim passes on what runs into it: its outflow carries it all on. Only a
    // closed lake (stopped at its share of the map, evaporating) keeps it.
    let mut closed = lakes.clone();
    for v in &mut closed.data {
        if *v != 0 && spills[*v as usize - 1] {
            *v = 0;
        }
    }
    let drained = drainage(&ground.heights, frame.cell * frame.cell, Some(&closed));
    let (flow, parent, filled) = (&drained.flow.data, &drained.parent, &drained.filled);
    let heights = &ground.heights.data;
    let running: Vec<bool> =
        (0..n).map(|k| flow[k] >= spec.source && lakes.data[k] == 0 && filled[k] - heights[k] < spec.pond).collect();

    // The main stem through each sample: the running sample draining most of those running into it.
    let mut main = vec![u32::MAX; n];
    for k in 0..n {
        let p = parent[k] as usize;
        if running[k] && p != k && running[p] && (main[p] == u32::MAX || flow[k] > flow[main[p] as usize]) {
            main[p] = k as u32;
        }
    }
    // Lines of samples, from the sources down (every sample visited before the one it runs to).
    let mut line_of = vec![u32::MAX; n];
    let mut lines: Vec<Vec<u32>> = Vec::new();
    for &k in drained.order.iter().rev() {
        let k = k as usize;
        if !running[k] {
            continue;
        }
        let line = match main[k] {
            u32::MAX => {
                lines.push(Vec::new());
                lines.len() - 1
            }
            m => line_of[m as usize] as usize,
        };
        lines[line].push(k as u32);
        line_of[k] = line as u32;
        // A branch ends where it joins a larger stream, or at the hollow it runs into.
        let p = parent[k] as usize;
        if p != k && (!running[p] || main[p] != k as u32) {
            lines[line].push(p as u32);
        }
    }

    // The largest, long enough, smoothed.
    let position = |k: u32| {
        let (i, j) = ground.heights.coords(k as usize);
        frame.position(i, j)
    };
    let length = |points: &[[f32; 2]]| -> f32 { points.windows(2).map(|p| distance(p[0], p[1])).sum() };
    let mut kept: Vec<(Vec<[f32; 2]>, Vec<f32>)> = lines
        .iter()
        .filter(|l| l.len() >= 2)
        .map(|l| (l.iter().map(|&k| position(k)).collect::<Vec<_>>(), l.iter().map(|&k| flow[k as usize]).collect()))
        .filter(|(points, _)| length(points) >= spec.shortest)
        .collect();
    // Largest first (by the area drained at the mouth; the earlier traced of equals).
    let mut ranked: Vec<usize> = (0..kept.len()).collect();
    ranked.sort_by(|&a, &b| {
        let (fa, fb) = (kept[a].1[kept[a].1.len() - 1], kept[b].1[kept[b].1.len() - 1]);
        fb.partial_cmp(&fa).expect("finite flow").then(a.cmp(&b))
    });
    ranked.truncate(spec.most as usize);
    let mut taken: Vec<(Vec<[f32; 2]>, Vec<f32>)> = ranked.iter().map(|&i| std::mem::take(&mut kept[i])).collect();
    for (points, _) in &mut taken {
        smooth(points, spec.smooth);
    }
    if let Some([scale, amount]) = spec.meander {
        let wander = Fractal::fbm(derive(seed, salt("stream meander")) as u32, 2);
        for index in 0..taken.len() {
            let (done, rest) = taken.split_at_mut(index);
            let points = &mut rest[0].0;
            meander(points, ground, &wander, index, scale, amount);
            // A branch's mouth onto a larger stream (meandered before it) stays on it.
            let last = points[points.len() - 1];
            let onto = done
                .iter()
                .flat_map(|(line, _)| line.windows(2))
                .map(|seg| {
                    let (d, t) = to_segment(last, seg[0], seg[1]);
                    (d, [lerp(seg[0][0], seg[1][0], t), lerp(seg[0][1], seg[1][1], t)])
                })
                .fold(None::<(f32, [f32; 2])>, |best, c| match best {
                    Some(b) if b.0 <= c.0 => Some(b),
                    _ => Some(c),
                });
            if let Some((d, at)) = onto
                && d <= 2.0 * amount + 2.0
            {
                let n = points.len();
                points[n - 1] = at;
            }
        }
    }

    // Water and width along each, from the ground as it lies.
    let most = taken.iter().flat_map(|(_, f)| f.iter().copied()).fold(0.0f32, max);
    let noise = Fractal::fbm(derive(seed, salt("stream width")) as u32, 2);
    let mut levels: Vec<f32> = Vec::new();
    let mut streams: Vec<Stream> = Vec::new();
    let mut pool_of: Vec<Vec<u16>> = Vec::new();
    let mut depth_of: Vec<Vec<f32>> = Vec::new();
    for (index, (mut points, mut flows)) in taken.into_iter().enumerate() {
        let (mut surface, mut pools, mut width, mut depth) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut lowest, mut current, mut s) = (f32::MAX, f32::MAX, 0.0f32);
        for (i, p) in points.iter().enumerate() {
            if i > 0 {
                s += distance(points[i - 1], *p);
            }
            // Over a shallow hollow the water stands at its spill point.
            let (ci, cj, _, _) = frame.cell_at(p[0], p[1]);
            let under = max(ground.height_at(p[0], p[1]), filled[cj * frame.nx + ci]);
            lowest = min(lowest, under - spec.sunk);
            if pools.is_empty() || lowest < current - spec.step {
                if levels.len() >= MOST_POOLS {
                    break;
                }
                current = lowest;
                levels.push(current);
            }
            surface.push(current);
            pools.push(levels.len() as u16);
            let share = (flows[i] / most).sqrt();
            let wobble = 1.0 + 0.25 * noise.sample(s / 25.0, index as f32 * 7.31);
            width.push(lerp(spec.width[0], spec.width[1], share) * wobble);
            depth.push(lerp(spec.depth[0], spec.depth[1], share));
        }
        points.truncate(surface.len());
        flows.truncate(surface.len());
        if points.len() < 2 {
            continue;
        }
        streams.push(Stream { points, flow: flows, surface, width });
        pool_of.push(pools);
        depth_of.push(depth);
    }

    // Each sample takes the nearest stream's channel (the larger's, of equals).
    let mut nearest = vec![f32::MAX; n];
    let mut on: Vec<(u32, u32, f32)> = vec![(u32::MAX, 0, 0.0); n];
    for (si, stream) in streams.iter().enumerate() {
        for seg in 0..stream.points.len() - 1 {
            let (a, b) = (stream.points[seg], stream.points[seg + 1]);
            let reach = 0.5 * max(stream.width[seg], stream.width[seg + 1]) + max(spec.bank, WIDEST_BANK);
            let (i0, j0, _, _) = frame.cell_at(min(a[0], b[0]) - reach, min(a[1], b[1]) - reach);
            let (i1, j1, _, _) = frame.cell_at(max(a[0], b[0]) + reach, max(a[1], b[1]) + reach);
            for j in j0..=min_usize(j1 + 1, frame.nz - 1) {
                for i in i0..=min_usize(i1 + 1, frame.nx - 1) {
                    let k = j * frame.nx + i;
                    let (d, t) = to_segment(frame.position(i, j), a, b);
                    let w = 0.5 * lerp(stream.width[seg], stream.width[seg + 1], t);
                    if d < nearest[k] && d < w + max(spec.bank, WIDEST_BANK) {
                        nearest[k] = d;
                        on[k] = (si as u32, seg as u32, t);
                    }
                }
            }
        }
    }
    let mut pools = Grid::new(frame.nx, frame.nz, 0u16);
    for k in 0..n {
        let (si, seg, t) = on[k];
        if si == u32::MAX {
            continue;
        }
        let (stream, seg) = (&streams[si as usize], seg as usize);
        let at = if t < 0.5 { seg } else { seg + 1 };
        let (level, pool) = (stream.surface[at], pool_of[si as usize][at]);
        let w = 0.5 * lerp(stream.width[seg], stream.width[seg + 1], t);
        let d = nearest[k];
        let h = ground.heights.data[k];
        if d < w {
            let u = d / w;
            let depth = lerp(depth_of[si as usize][seg], depth_of[si as usize][seg + 1], t);
            ground.heights.data[k] = min(h, level - depth * (1.0 - u * u));
            if ground.heights.data[k] < level {
                pools.data[k] = pool;
            }
        } else {
            // As wide as keeps it walkable where the land stands high over the water, or low under it
            // (a levee where the stream crosses a shallow hollow).
            let rise = (h - level - FREEBOARD).abs();
            let bank = clamp(1.5 * rise / BANK_SLOPE, spec.bank, max(spec.bank, WIDEST_BANK));
            if d - w >= bank {
                continue;
            }
            let t = smoothstep(0.0, 1.0, (d - w) / bank);
            // Never below the water on the bank: a levee where the land beside is lower.
            ground.heights.data[k] = max(lerp(level + FREEBOARD, h, t), level + FREEBOARD * (1.0 - t));
        }
    }
    Network { streams, pools, levels }
}

/// Distance between two points.
fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (x, z) = (b[0] - a[0], b[1] - a[1]);
    (x * x + z * z).sqrt()
}

/// Distance from `p` to the segment `a`–`b`, and how far along it the nearest point is, 0..1.
fn to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let length2 = dx * dx + dz * dz;
    let t = if length2 > 0.0 { clamp01(((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / length2) } else { 0.0 };
    let (x, z) = (a[0] + t * dx - p[0], a[1] + t * dz - p[1]);
    ((x * x + z * z).sqrt(), t)
}

/// `points` moved off their line, sideways, by up to `amount` metres of `wander` (along the line,
/// in bends of `scale` metres), where the ground under them is flat, easing in from nothing over
/// the line's last `scale` metres so its mouth stays where it was.
fn meander(points: &mut [[f32; 2]], ground: &Heightfield, wander: &Fractal, index: usize, scale: f32, amount: f32) {
    let n = points.len();
    if n < 3 {
        return;
    }
    let mut along = vec![0.0f32; n];
    for i in 1..n {
        along[i] = along[i - 1] + distance(points[i - 1], points[i]);
    }
    let total = along[n - 1];
    let frame = ground.frame;
    let line = points.to_vec();
    for i in 1..n - 1 {
        let (a, b) = (line[i - 1], line[i + 1]);
        let (tx, tz) = (b[0] - a[0], b[1] - a[1]);
        let length = (tx * tx + tz * tz).sqrt();
        if length < 1e-4 {
            continue;
        }
        let (i0, j0) = frame.nearest(line[i][0], line[i][1]);
        let flat = 1.0 - smoothstep(0.06, 0.25, ground.slope(i0, j0));
        let mouth = smoothstep(0.0, scale, total - along[i]);
        let off = amount * flat * mouth * wander.sample(along[i] / scale, index as f32 * 7.31 + 0.5);
        points[i] = [line[i][0] - tz / length * off, line[i][1] + tx / length * off];
    }
}

/// `passes` of a [1/4, 1/2, 1/4] average over the line's inner points: the grid's steps eased
/// into curves, its ends where they were.
fn smooth(points: &mut [[f32; 2]], passes: u32) {
    let n = points.len();
    for _ in 0..passes {
        let mut last = points[0];
        for i in 1..n.saturating_sub(1) {
            let here = points[i];
            let next = points[i + 1];
            points[i] =
                [0.25 * last[0] + 0.5 * here[0] + 0.25 * next[0], 0.25 * last[1] + 0.5 * here[1] + 0.25 * next[1]];
            last = here;
        }
    }
}

fn min_usize(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Land;
    use crate::recipe::Recipe;
    use crate::tests::valley_json;

    fn with_streams(streams: serde_json::Value) -> Recipe {
        let mut v = valley_json();
        v["streams"] = streams;
        Recipe::from_value(v).unwrap()
    }

    #[test]
    fn streams_run_downhill_in_pools_that_are_lakes() {
        let recipe = with_streams(json!({ "source": 300, "shortest": 10, "pond": 4, "width": [0.8, 2.5] }));
        let land = Land::shape(&recipe, 2);
        assert_eq!(land.fingerprint(), Land::shape(&recipe, 2).fingerprint());
        let network = land.streams.as_ref().expect("the recipe has streams");
        assert!(!network.streams.is_empty(), "no stream");
        for s in &network.streams {
            // Its water never climbs, from its source to its mouth.
            assert!(s.surface.windows(2).all(|w| w[1] <= w[0]), "{:?}", s.surface);
        }
        // Every pool is a lake: the water over a channel is its pool's level.
        let mut wet = 0;
        for (k, &p) in network.pools.data.iter().enumerate() {
            if p == 0 {
                continue;
            }
            let (i, j) = network.pools.coords(k);
            let [x, z] = land.frame().position(i, j);
            let water = land.water_at(x, z).expect("water over a pool");
            assert!(water >= network.levels[p as usize - 1] - 1e-4);
            wet += 1;
        }
        assert!(wet > 0);
        // Without streams, fewer lakes and none of these.
        let plain = Land::shape(&Recipe::from_value(valley_json()).unwrap(), 2);
        assert!(plain.streams.is_none() && plain.hydrology.lakes.len() < land.hydrology.lakes.len());
    }

    /// A lake risen to its rim spills on, and its water with it; one stopped at its share of the
    /// map keeps what runs into it.
    #[test]
    fn a_lake_full_to_its_rim_spills_and_a_capped_one_keeps_its_water() {
        use crate::grid::{Frame, Heightfield};
        let frame = Frame::centred([40.0, 40.0], 1.0);
        let mut ground = Heightfield::flat(frame, 0.0);
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                let [x, z] = frame.position(i, j);
                let bowl = (2.0 - (x * x + z * z).sqrt() / 4.0).max(0.0);
                ground.heights.set(i, j, 5.0 - 0.1 * x - bowl);
            }
        }
        let water = |cap: f32| -> crate::recipe::Water {
            serde_json::from_value(json!({ "min_area": 1, "min_depth": 0.05, "max_fraction": cap })).unwrap()
        };
        let (_, lakes, spills) = crate::water::fill_and_spill(&ground, &water(0.5));
        assert_eq!((lakes.len(), spills), (1, vec![true]), "the bowl fills and spills downhill");
        let (_, lakes, spills) = crate::water::fill_and_spill(&ground, &water(0.002));
        assert_eq!((lakes.len(), spills), (1, vec![false]), "capped below its rim");
    }

    #[test]
    fn streams_are_checked() {
        let mut v = valley_json();
        v["streams"] = json!({ "width": [4, 2] });
        assert!(Recipe::from_value(v).unwrap_err().contains("streams.width"));
    }
}
