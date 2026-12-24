//! Climate: the prevailing wind, and rain falling where that wind is forced up over the land
//! (orographic rain), less in the lee of what it crossed (rain shadow).
//!
//! Air arrives from upwind carrying water vapour (as much as long flat land leaves it). As it
//! travels:
//!
//! - **Rising wrings it out.** Air forced up a slope cools, and a rise of `rise` metres
//!   condenses all but a share `1/e` of its vapour into cloud water; a little condenses over
//!   flat land too, over `reach` metres.
//! - **Cloud water falls as rain** over `fall` metres: rain lands downwind of where the air rose,
//!   so the heaviest rain lies on the windward slopes and spills a little over the crests;
//!   **sinking air dries**, warming and evaporating its cloud as fast as rising air made it.
//! - **The air recovers** its vapour over `recover` metres (evaporation from the land below), so
//!   a rain shadow is deepest just past a range and fades beyond it.
//!
//! It is the steady state of those processes along the wind (after Smith & Barstad 2004's
//! linear model of orographic rain, with its two delays), solved in one upwind sweep: with the
//! wind's components both positive the samples are visited in row order, each from its upwind
//! neighbours already visited (the axes are flipped for other winds). Rain is reported relative
//! to the land's mean, on a grid `cell` metres apart (rain varies over kilometres, and the sweep
//! costs one visit a sample).
//!
//! [`crate::evolve`] weights the area each place drains by it (rivers cut harder where more rain
//! falls; snow feeds glaciers), and ground moisture shifts with it (`moisture`), so forests stand
//! on the windward side of a range and the lee is dry.
//!
//! Like every stage it follows the simulation's math (basic float operations and `sqrt`, a fixed
//! order, one thread).

use serde::{Deserialize, Serialize};

use crate::grid::{Grid, Heightfield};
use crate::num::{clamp, max};

/// The recipe's climate (`climate`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Climate {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// Where the prevailing wind blows towards, `(x, z)` (normalised when read).
    pub wind: [f32; 2],
    /// Rise that condenses all but `1/e` of the air's vapour, metres: less makes a range wring
    /// more rain out of the air and cast a deeper shadow.
    pub rise: f32,
    /// How far air travels over flat land before raining out by `1/e`, metres.
    pub reach: f32,
    /// How far cloud water drifts before it falls, metres: more spreads rain downwind and over
    /// the crests.
    pub fall: f32,
    /// How far air travels to recover its vapour by `1 - 1/e` after raining out, metres.
    pub recover: f32,
    /// Metres between the samples rain is found at (at least the map's cell).
    pub cell: f32,
    /// How much rain moves ground moisture: `moisture × (rain − 1)`, rain's excess held to −1..1.
    pub moisture: f32,
}

impl Default for Climate {
    fn default() -> Self {
        Climate {
            note: None,
            wind: [1.0, 0.0],
            rise: 1000.0,
            reach: 10000.0,
            fall: 500.0,
            recover: 6000.0,
            cell: 32.0,
            moisture: 0.25,
        }
    }
}

impl Climate {
    /// What is wrong with this climate, if anything (said of its fields, without the recipe's name).
    pub fn validate(&self) -> Result<(), String> {
        let [x, z] = self.wind;
        if !(x.is_finite() && z.is_finite() && x * x + z * z > 0.0) {
            return Err(format!("climate.wind must be a finite non-zero direction, is {:?}", self.wind));
        }
        for (what, v) in [
            ("rise", self.rise),
            ("reach", self.reach),
            ("fall", self.fall),
            ("recover", self.recover),
            ("cell", self.cell),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("climate.{what} must be positive, is {v}"));
            }
        }
        if !(0.0..=1.0).contains(&self.moisture) {
            return Err(format!("climate.moisture must be within 0..1, is {}", self.moisture));
        }
        Ok(())
    }
}

/// Rain at every sample of the heights `h` (`nx` by `nz`, `dx` metres apart), relative to the
/// land's mean (1: average), into `out`. Rain does not depend on where the land lies, only on its
/// shape under the wind.
pub fn rain(spec: &Climate, h: &[f32], nx: usize, nz: usize, dx: f32, out: &mut [f32]) {
    let n = nx * nz;
    debug_assert!(h.len() == n && out.len() == n);
    let [wx, wz] = spec.wind;
    let length = (wx * wx + wz * wz).sqrt();
    let (ax, az) = ((wx / length).abs(), (wz / length).abs());
    let (flip_x, flip_z) = (wx < 0.0, wz < 0.0);
    // Per sample, along the wind: the share of the vapour condensing over flat land, the share
    // of the cloud water falling, and the share of the deficit recovered.
    let (condense, fall, recover) = (dx / spec.reach, dx / spec.fall, dx / spec.recover);
    // Air arriving from beyond the map is as it would be after long flat land: as much vapour
    // recovering as condensing, as much cloud falling as forming.
    let q0 = recover / (condense + recover);
    let c0 = condense * q0 / fall;
    let (mut vapour, mut cloud) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut total = 0.0f32;
    for jj in 0..nz {
        let j = if flip_z { nz - 1 - jj } else { jj };
        for ii in 0..nx {
            let i = if flip_x { nx - 1 - ii } else { ii };
            let k = j * nx + i;
            // Upwind along each axis: the sample already visited, or air arriving from beyond
            // the map (at the flat land's steady state, over ground as high as the border).
            let west = if ii > 0 { Some(if flip_x { k + 1 } else { k - 1 }) } else { None };
            let north = if jj > 0 { Some(if flip_z { k + nx } else { k - nx }) } else { None };
            let (qw, cw, hw) = west.map_or((q0, c0, h[k]), |u| (vapour[u], cloud[u], h[u]));
            let (qn, cn, hn) = north.map_or((q0, c0, h[k]), |u| (vapour[u], cloud[u], h[u]));
            // The rise of the ground along the wind over the step: rising air condenses vapour,
            // sinking air warms and evaporates its cloud.
            let climb = ax * (h[k] - hw) + az * (h[k] - hn);
            let rate = condense + max(0.0, climb) / spec.rise;
            let evaporate = max(0.0, -climb) / spec.rise;
            // Implicit upwind steps of the steady transport: a sample's vapour and cloud are
            // what arrives, less what condenses (or falls) there, plus what recovers.
            let q = (ax * qw + az * qn + recover) / (ax + az + rate + recover);
            let c = (ax * cw + az * cn + rate * q) / (ax + az + fall + evaporate);
            vapour[k] = q;
            cloud[k] = c;
            out[k] = fall * c;
            total += out[k];
        }
    }
    let mean = total / n as f32;
    if mean > 0.0 {
        out.iter_mut().for_each(|r| *r /= mean);
    } else {
        out.iter_mut().for_each(|r| *r = 1.0);
    }
}

/// [`rain`] over a whole map's ground, found every [`Climate::cell`] metres (or every sample, on
/// a coarser map) and interpolated between.
pub fn rain_over(spec: &Climate, ground: &Heightfield) -> Grid<f32> {
    let frame = ground.frame;
    let step = max(1.0, (spec.cell / frame.cell).floor()) as usize;
    let (cx, cz) = ((frame.nx - 1).div_ceil(step) + 1, (frame.nz - 1).div_ceil(step) + 1);
    let at = |i: usize, j: usize| ground.heights.get(min_index(i * step, frame.nx), min_index(j * step, frame.nz));
    let coarse: Vec<f32> = (0..cx * cz).map(|k| at(k % cx, k / cx)).collect();
    let mut wet = vec![1.0f32; cx * cz];
    rain(spec, &coarse, cx, cz, frame.cell * step as f32, &mut wet);
    let mut out = Grid::new(frame.nx, frame.nz, 1.0f32);
    for j in 0..frame.nz {
        let (cj, fz) = (j / step, (j % step) as f32 / step as f32);
        let cj1 = (cj + 1).min(cz - 1);
        for i in 0..frame.nx {
            let (ci, fx) = (i / step, (i % step) as f32 / step as f32);
            let ci1 = (ci + 1).min(cx - 1);
            let top = wet[cj * cx + ci] * (1.0 - fx) + wet[cj * cx + ci1] * fx;
            let bottom = wet[cj1 * cx + ci] * (1.0 - fx) + wet[cj1 * cx + ci1] * fx;
            out.set(i, j, top * (1.0 - fz) + bottom * fz);
        }
    }
    out
}

/// What rain does to ground moisture at a sample with `rain` (relative to the mean).
pub fn moisture_shift(spec: &Climate, rain: f32) -> f32 {
    spec.moisture * clamp(rain - 1.0, -1.0, 1.0)
}

fn min_index(i: usize, n: usize) -> usize {
    i.min(n - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::min;

    /// A ridge across the wind, rising from x = 40 to its crest at x = 60 and falling to x = 80.
    fn ridge(nx: usize, nz: usize) -> Vec<f32> {
        (0..nx * nz)
            .map(|k| {
                let x = (k % nx) as f32;
                let d = (x - 60.0).abs();
                if d < 20.0 { 800.0 * (1.0 - d / 20.0) } else { 0.0 }
            })
            .collect()
    }

    #[test]
    fn flat_land_rains_evenly() {
        let (nx, nz) = (40, 30);
        let mut out = vec![0.0; nx * nz];
        rain(&Climate::default(), &vec![10.0; nx * nz], nx, nz, 32.0, &mut out);
        let (low, high) = out.iter().fold((f32::MAX, f32::MIN), |(a, b), &r| (min(a, r), max(b, r)));
        assert!(high - low < 0.25, "{low}..{high}");
    }

    #[test]
    fn a_range_rains_on_its_windward_side_and_shadows_its_lee() {
        let (nx, nz) = (140, 8);
        let h = ridge(nx, nz);
        let row = |out: &[f32], i: usize| out[4 * nx + i];
        let mut east = vec![0.0; nx * nz];
        rain(&Climate { wind: [1.0, 0.0], ..Climate::default() }, &h, nx, nz, 32.0, &mut east);
        // Windward slope wetter than the plain before it; the lee drier than both.
        assert!(row(&east, 55) > 2.0 * row(&east, 20), "{} vs {}", row(&east, 55), row(&east, 20));
        assert!(row(&east, 100) < 0.9 * row(&east, 20), "{} vs {}", row(&east, 100), row(&east, 20));
        // The wind reversed: the same sides swap.
        let mut west = vec![0.0; nx * nz];
        rain(&Climate { wind: [-1.0, 0.0], ..Climate::default() }, &h, nx, nz, 32.0, &mut west);
        assert!(row(&west, 65) > row(&west, 55) && row(&east, 55) > row(&east, 65));
        assert!(row(&west, 20) < row(&west, 100));
    }

    #[test]
    fn a_diagonal_wind_sees_the_range_too() {
        let (nx, nz) = (140, 140);
        let h = ridge(nx, nz);
        let mut out = vec![0.0; nx * nz];
        rain(&Climate { wind: [1.0, 1.0], ..Climate::default() }, &h, nx, nz, 32.0, &mut out);
        let at = |i: usize| out[100 * nx + i];
        assert!(at(55) > 2.0 * at(20) && at(110) < at(20), "{} {} {}", at(20), at(55), at(110));
    }
}
