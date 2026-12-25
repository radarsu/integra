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

use crate::evolve::{Drainage, Lattice};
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

/// The ice over the evolving land, with its working space, on a [`Lattice`].
pub(crate) struct Glaciers {
    /// Ice passing through each sample (the snow gathered upstream less what melted), m² of
    /// snow-line-relief-weighted area.
    flux: Vec<f32>,
    /// The ice surface over each sample and how much further it spreads, metres (none on the rim).
    surface: Vec<f32>,
    reach: Vec<f32>,
    /// Ice depth over each sample, metres.
    pub(crate) depth: Vec<f32>,
    /// 1 where ice spreading from a neighbour may have more to say than when it was last asked.
    stale: Vec<u8>,
}

impl Glaciers {
    pub(crate) fn new(lattice: Lattice) -> Glaciers {
        let none = vec![0.0; lattice.len()];
        Glaciers {
            flux: none.clone(),
            surface: none.clone(),
            reach: none.clone(),
            depth: none,
            stale: vec![0; lattice.len()],
        }
    }

    /// Find the ice over the land `h` (samples `dx` apart), whose water runs as `drainage` says, snow falling as
    /// `rain`.
    pub(crate) fn settle(&mut self, spec: &Ice, h: &[f32], dx: f32, drainage: &Drainage, rain: &[f32]) {
        let lattice = drainage.lattice;
        let (low, high) = lattice.rows().fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), row| {
            let (a, b) = range(&h[row]);
            (min(low, a), max(high, b))
        });
        let relief = max(high - low, 1e-3);
        let line = low + spec.snowline * relief;

        // Mass balance, passed down the drainage from the heads.
        for row in lattice.rows() {
            balance(&mut self.flux[row.clone()], &h[row.clone()], &rain[row], [line, relief, dx * dx, spec.melt]);
        }
        drainage.pass_down(&mut self.flux, |flux| max(0.0, flux));
        let most = lattice.rows().fold(0.0, |most, row| max(most, range(&self.flux[row]).1));
        if most <= 0.0 {
            self.depth.fill(0.0);
            return;
        }

        // Each sample's own ice, then the surface spread across the valleys.
        let mut widest = 0.0f32;
        for row in lattice.rows() {
            own(
                [&mut self.surface[row.clone()], &mut self.reach[row.clone()]],
                [&self.flux[row.clone()], &h[row.clone()]],
                [most, spec.thickness, spec.width],
            );
            widest = max(widest, range(&self.reach[row]).1);
        }
        self.spread(h, dx, lattice, min_usize((widest / dx).floor() as usize + 1, MOST_PASSES));
        for ((depth, surface), h) in self.depth.iter_mut().zip(&self.surface).zip(h) {
            *depth = max(0.0, surface - h);
        }
    }

    /// Spread the ice's surface over the ground `h` lower than it, in at most `passes` sweeps of the map, each sample
    /// taking the highest that reaches it from its neighbours as they stand.
    ///
    /// Asked again, a sample answers as before unless a neighbour's ice has changed: only then is it.
    fn spread(&mut self, h: &[f32], dx: f32, lattice: Lattice, passes: usize) {
        let Glaciers { surface, reach, stale, .. } = self;
        let s = lattice.stride;
        // Straight across, then aslant; and how far those are.
        let around = [
            1usize.wrapping_neg(),
            1,
            s.wrapping_neg(),
            s,
            (s + 1).wrapping_neg(),
            (s - 1).wrapping_neg(),
            s - 1,
            s + 1,
        ];
        let steps: [f32; 8] = std::array::from_fn(|n| if n < 4 { 1.0 } else { std::f32::consts::SQRT_2 } * dx);
        let falls = steps.map(|step| SURFACE_FALL * step);
        stale.fill(0);
        for row in lattice.rows() {
            for k in row {
                if reach[k] >= steps[0] {
                    around.iter().for_each(|step| stale[k.wrapping_add(*step)] = 1);
                }
            }
        }
        for _ in 0..passes {
            let mut changed = false;
            for row in lattice.rows() {
                let mut k = row.start;
                while k < row.end {
                    // Eight at a time while there is nothing to ask.
                    if stale[k..].first_chunk::<8>().is_some_and(|eight| u64::from_le_bytes(*eight) == 0) {
                        k += 8;
                        continue;
                    }
                    if std::mem::take(&mut stale[k]) == 1 {
                        let before = max(surface[k], h[k]);
                        let (mut highest, mut left) = (before, 0.0);
                        for n in 0..8 {
                            let m = k.wrapping_add(around[n]);
                            let level = surface[m] - falls[n];
                            if reach[m] >= steps[n] && level > highest {
                                (highest, left) = (level, reach[m] - steps[n]);
                            }
                        }
                        if highest > before {
                            (surface[k], reach[k]) = (highest, left);
                            changed = true;
                            if left >= steps[0] {
                                around.iter().for_each(|step| stale[k.wrapping_add(*step)] = 1);
                            }
                        }
                    }
                    k += 1;
                }
            }
            if !changed {
                break;
            }
        }
    }
}

/// What a row of samples gathers of snow, or loses to melting (below 0), by the land's heights `h`: the snow `line`,
/// the land's `relief`, the area of a sample and how fast ice melts.
#[inline(never)]
fn balance(flux: &mut [f32], h: &[f32], rain: &[f32], [line, relief, cell, melt]: [f32; 4]) {
    for ((flux, h), rain) in flux.iter_mut().zip(h).zip(rain) {
        let above = (h - line) / relief;
        *flux = cell * if above > 0.0 { above * rain } else { melt * above };
    }
}

/// The surface of a row of samples' own ice over the ground `h` and how far it spreads, by the ice passing through
/// against the `most` anywhere, where that is `thickness` deep and `width` across.
#[inline(never)]
fn own([surface, reach]: [&mut [f32]; 2], [flux, h]: [&[f32]; 2], [most, thickness, width]: [f32; 3]) {
    let n = surface.len();
    let (reach, flux, h) = (&mut reach[..n], &flux[..n], &h[..n]);
    for i in 0..n {
        let share = flux[i] / most;
        // Powers by square roots only (the simulation's math): share^0.3125 and share^0.375.
        let quarter = share.sqrt().sqrt();
        let eighth = quarter.sqrt();
        let thick = thickness * quarter * eighth.sqrt();
        let wide = width * quarter * eighth;
        surface[i] = if flux[i] > 0.0 { h[i] + thick } else { f32::NEG_INFINITY };
        reach[i] = if flux[i] > 0.0 { 0.5 * wide } else { 0.0 };
    }
}

/// The lowest and highest of `values`, eight running ones at a time.
fn range(values: &[f32]) -> (f32, f32) {
    let (mut low, mut high) = ([f32::INFINITY; 8], [f32::NEG_INFINITY; 8]);
    let (eights, rest) = values.as_chunks::<8>();
    for eight in eights {
        for n in 0..8 {
            low[n] = min(low[n], eight[n]);
            high[n] = max(high[n], eight[n]);
        }
    }
    let low = low.iter().chain(rest).fold(f32::INFINITY, |a, &b| min(a, b));
    let high = high.iter().chain(rest).fold(f32::NEG_INFINITY, |a, &b| max(a, b));
    (low, high)
}

fn min_usize(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}
