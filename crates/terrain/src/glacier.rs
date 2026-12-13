//! Glaciers in the evolving land ([`crate::evolve`]): ice gathering above the snow line and
//! flowing down the valleys, scouring them into U-shaped troughs and their heads into cirques.
//!
//! Every few steps of the evolution the ice is found again over the land as it stands:
//!
//! - **Mass balance.** Above the snow line (`snowline`, a share of the land's relief as it is
//!   now) more snow falls than melts, the more the higher, weighted by the climate's rain; below
//!   it ice melts, `melt` times as fast for as far below.
//! - **Flow.** Ice moves down the land's drainage as water does: each place passes on what it
//!   gathered and what reached it, less what melts there, so a glacier ends where its melt has
//!   spent its flux.
//! - **Thickness and width.** A glacier's trunk is `thickness` deep and `width` across where it
//!   carries the most ice, thinner and narrower as `flux^0.31` and `flux^0.375` (as a river's depth
//!   and width grow with its discharge), and its surface spreads across the valley, falling
//!   gently away from the trunk, over the ground lower than it: the ice fills the valley.
//! - **Scour.** The bed wears down in proportion to the ice over it (`scour`, per metre of ice,
//!   over the run). Where uplift and scour balance, the floor lies a set depth under a nearly
//!   flat ice surface: a flat-floored, steep-walled trough. Small glaciers joining a large one
//!   have shallower ice, so their floors hang above the trunk's; the heads, where ice gathers
//!   under a thin cover, are hollowed into cirques; the ice wears the highest ground nearest the
//!   snow line, so peaks rise little above it.
//!
//! With `tarns`, the hollows the ice scoured during its last few steps are left open for the
//! water stage to fill, as the lakes in glaciated valleys are.
//!
//! The ice is found on the evolution's coarse grid every few steps (it changes slowly), and its
//! surface spreads in a fixed number of passes bounded by the widest glacier: the cost is a few
//! visits a sample per step.

use serde::{Deserialize, Serialize};

use crate::num::{max, min};

/// How steeply a glacier's surface falls away across the valley from its trunk, rise over run.
const SURFACE_FALL: f32 = 0.05;
/// The most passes the ice surface spreads in.
const MOST_PASSES: usize = 48;

/// Ice in the evolving land (`evolve.ice`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Ice {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// The snow line, as a share of the land's relief (0: its lowest, 1: its highest).
    pub snowline: f32,
    /// How fast ice melts below the snow line, relative to how fast snow gathers above it.
    pub melt: f32,
    /// Ice depth over the trunk of the largest glacier, metres.
    pub thickness: f32,
    /// Width of the largest glacier, metres.
    pub width: f32,
    /// Metres a metre of ice wears from its bed over the whole run: a floor under `d` metres of
    /// ice keeps pace with uplift of `scour × d` metres over the run (the shape's relief, where
    /// it is highest).
    pub scour: f32,
    /// Whether the hollows the ice scoured last are left open for lakes.
    pub tarns: bool,
}

impl Default for Ice {
    fn default() -> Self {
        Ice { note: None, snowline: 0.6, melt: 2.0, thickness: 80.0, width: 700.0, scour: 1.5, tarns: true }
    }
}

impl Ice {
    /// What is wrong with this ice, if anything (said of its fields, without the recipe's name).
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.snowline) {
            return Err(format!("ice.snowline must be within 0..1, is {}", self.snowline));
        }
        for (what, v) in [("melt", self.melt), ("thickness", self.thickness), ("width", self.width)] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("ice.{what} must be positive, is {v}"));
            }
        }
        if !(self.scour.is_finite() && self.scour >= 0.0) {
            return Err(format!("ice.scour must be finite, >= 0, is {}", self.scour));
        }
        Ok(())
    }
}

/// The ice over the evolving land, with its working space.
pub(crate) struct Glaciers {
    /// Ice passing through each sample (the snow gathered upstream less what melted), m² of
    /// snow-line-relief-weighted area.
    flux: Vec<f32>,
    /// The ice surface over each sample and how much further it spreads, metres.
    surface: Vec<f32>,
    reach: Vec<f32>,
    /// Ice depth over each sample, metres.
    pub(crate) depth: Vec<f32>,
}

impl Glaciers {
    pub(crate) fn new(n: usize) -> Glaciers {
        Glaciers { flux: vec![0.0; n], surface: vec![0.0; n], reach: vec![0.0; n], depth: vec![0.0; n] }
    }

    /// Find the ice over the land `h` (`nx` by `nz`, `dx` apart), whose water runs from each
    /// sample to `receiver` (itself at an outlet or a pit), `order` listing every sample after
    /// its receiver, snow falling as `rain`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn settle(
        &mut self,
        spec: &Ice,
        h: &[f32],
        nx: usize,
        nz: usize,
        dx: f32,
        order: &[u32],
        receiver: &[u32],
        rain: &[f32],
    ) {
        let n = h.len();
        let (low, high) = h.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| (min(a, v), max(b, v)));
        let relief = max(high - low, 1e-3);
        let line = low + spec.snowline * relief;
        let cell = dx * dx;

        // Mass balance, passed down the drainage from the heads (the reverse of `order`).
        for k in 0..n {
            let above = (h[k] - line) / relief;
            self.flux[k] = cell * if above > 0.0 { above * rain[k] } else { spec.melt * above };
        }
        let mut most = 0.0f32;
        for &k in order.iter().rev() {
            let k = k as usize;
            let f = max(0.0, self.flux[k]);
            self.flux[k] = f;
            most = max(most, f);
            let r = receiver[k] as usize;
            if r != k {
                self.flux[r] += f;
            }
        }

        // Each sample's own ice, then the surface spread across the valleys.
        let mut widest = 0.0f32;
        for k in 0..n {
            let f = self.flux[k];
            if f > 0.0 && most > 0.0 {
                let share = f / most;
                // Powers by square roots only (the simulation's math): share^0.3125 and share^0.375.
                let quarter = share.sqrt().sqrt();
                let eighth = quarter.sqrt();
                let thick = spec.thickness * quarter * eighth.sqrt(); // share^0.3125
                let wide = spec.width * quarter * eighth; // share^0.375
                self.surface[k] = h[k] + thick;
                self.reach[k] = 0.5 * wide;
                widest = max(widest, 0.5 * wide);
            } else {
                self.surface[k] = f32::NEG_INFINITY;
                self.reach[k] = 0.0;
            }
        }
        let passes = min_usize((widest / dx).floor() as usize + 1, MOST_PASSES);
        let steps: [(isize, isize, f32); 8] = [
            (-1, 0, 1.0),
            (1, 0, 1.0),
            (0, -1, 1.0),
            (0, 1, 1.0),
            (-1, -1, std::f32::consts::SQRT_2),
            (1, -1, std::f32::consts::SQRT_2),
            (-1, 1, std::f32::consts::SQRT_2),
            (1, 1, std::f32::consts::SQRT_2),
        ];
        for _ in 0..passes {
            let mut changed = false;
            for j in 0..nz as isize {
                for i in 0..nx as isize {
                    let k = j as usize * nx + i as usize;
                    for &(di, dj, d) in &steps {
                        let (a, b) = (i + di, j + dj);
                        if a < 0 || b < 0 || a >= nx as isize || b >= nz as isize {
                            continue;
                        }
                        let m = b as usize * nx + a as usize;
                        let step = d * dx;
                        if self.reach[m] < step {
                            continue;
                        }
                        let surface = self.surface[m] - SURFACE_FALL * step;
                        if surface > self.surface[k] && surface > h[k] {
                            self.surface[k] = surface;
                            self.reach[k] = self.reach[m] - step;
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for k in 0..n {
            self.depth[k] = max(0.0, self.surface[k] - h[k]);
        }
    }
}

fn min_usize(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}
