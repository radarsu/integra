//! The erosion filter: branching gullies and the ridges between them, carved down every slope as
//! noise rather than by simulating water. Each sample is worked out on its own from the ground
//! around it, so it costs a few octaves of noise per sample, splits into chunks (with an apron
//! as wide as the coarsest octave's slope reach, and fixed [`Gullies::levels`]) and runs in any
//! order. It is one of the two ways a recipe's water wears the ground, instead of droplets
//! ([`Hydraulic`](crate::recipe::Hydraulic)), and runs after the talus slide
//! ([`crate::erosion`]).
//!
//! How a sample is carved, octave by octave, coarse to fine:
//!
//! - **Stripes down the slope.** Gullies run the way water would flow, down the gradient
//!   (measured [`SLOPE_REACH`] of the octave's spacing each way, so gullies follow the lie of the
//!   land at their own scale), so the octave is a wave across the flow: its phase is the
//!   distance across the flow from a cell's centre over the cell's gully spacing (the octave's,
//!   strayed by up to [`SPACING_SPREAD`]), plus the cell's own random phase. The plane is cut
//!   into square cells of a lattice ([`CELL`] spacings wide; rotated and shifted from octave to
//!   octave so no two octaves share lines); the four cells around a sample each give the wave
//!   turned to the sample's own flow around the cell's centre, and their (cos, sin) pairs are
//!   mixed with quintic weights, so the gullies shift, bend and change pitch from cell to cell
//!   yet stay continuous. Waves out of step partly cancel when mixed; the mixed pair is
//!   normalised back to full strength where it is long enough to keep its direction
//!   ([`NORMALISE_ABOVE`]), so gullies keep their depth across cells without spikes where the
//!   waves cancel out.
//! - **Profile.** The wave's cosine is the height of ridges (1) and gully floors (-1); towards
//!   [`Gullies::ridges`] the ridges become knife edges and towards [`Gullies::creases`] the floors
//!   become V-shaped (both through `sqrt`, from the half-angle of the phase).
//! - **Strength by slope.** Where the ground is flat the flow has no direction and stripes would
//!   fold chaotically, and gentle ground (a valley floor) is where sediment settles rather than
//!   where gullies cut, so the octave fades in between the two [`Gullies::slopes`] (a
//!   smoothstep) and below them gives way to a *target*: for the first octave the sample's
//!   altitude between the two [`Gullies::levels`] (valley floors take the gully floors' level,
//!   peaks the ridges'), so gullies merge into V-shaped valleys and ridges run up into crisp
//!   peaks; for every later octave, the octave before's result, so coarse ridges and creases
//!   carry through the fine ones.
//! - **Branching.** The walls an octave cuts add their slope to the gradient the next octave
//!   follows (the wave's derivative across the flow), so finer gullies run diagonally down the
//!   walls of coarser ones into them, the dendritic pattern of eroded slopes; where an octave was
//!   not cut in full, finer ones are cut less, by [`Gullies::detail`].
//!
//! The octaves' offsets are added to the ground: [`Gullies::depth`] for the coarsest, each finer
//! one [`Gullies::gain`] of the depth and [`Gullies::lacunarity`] of the spacing of the one
//! before. Octaves finer than the samples can hold ([`MIN_SPACING`]) are left out.
//!
//! Only basic float operations, `sqrt` and `floor` (the trigonometry is
//! [`crate::num::sin_cos_turns`]'s polynomials), so the ground is the same to the bit on every
//! target.
//!
//! The technique is Rune Skovbo Johansen's *Fast and Gorgeous Erosion Filter*
//! (blog.runevision.com, March 2026), a refinement of erosion shaders by Clay John (2018) and
//! Fewes (2023): gully stripes turned to the local gradient around per-cell pivots and blended
//! between cells, octaves steered by the slopes before them, fading towards a target on flat
//! ground. This module is written from that published description with choices of its own (the
//! four-cell quintic blend with random phases and pitches, slopes measured at each octave's
//! scale, wall-slope steering, the half-angle profiles, slope thresholds, the detail mix); none
//! of its MPL-2.0 shader source is used.

use integra_math::ease::smoothstep;

use crate::grid::Heightfield;
use crate::num::{clamp, derive, fade, hash2, lerp, max, sin_cos_turns};
use crate::recipe::Gullies;

/// Finest gully spacing an octave may have, in samples: finer stripes alias on the grid.
pub const MIN_SPACING: f32 = 5.0;
/// How far each way an octave measures the ground's slope, in its gully spacings: gullies follow
/// the lie of the land at their own scale, not every bump of finer noise.
pub const SLOPE_REACH: f32 = 0.25;
/// Side of a cell of an octave's lattice, in its gully spacings: larger cells bend gullies more
/// (each cell's stripes turn around its centre), smaller ones break them into grain.
pub const CELL: f32 = 1.5;
/// How far a cell's gully spacing may stray from its octave's, as a share of it either way.
pub const SPACING_SPREAD: f32 = 0.3;
/// Length of the mixed (cos, sin) pair from which it is normalised to full strength; shorter
/// pairs (waves nearly cancelling) are scaled up by the same factor as one this long, so
/// strength stays continuous and nothing spikes.
pub const NORMALISE_ABOVE: f32 = 0.5;

/// Carve a recipe's gullies into the ground (see the module docs).
pub fn carve(field: &mut Heightfield, gullies: &Gullies, seed: u64) {
    let frame = field.frame;
    let (low, high) = match gullies.levels {
        Some([low, high]) => (low, high),
        None => field.range(),
    };
    let filter = Filter::new(gullies, frame.cell, seed, low, high);
    let base = field.clone();
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let [x, z] = frame.position(i, j);
            let h = base.heights.get(i, j);
            field.heights.set(i, j, h + filter.offset(&base, i, j, x, z, h));
        }
    }
}

/// The ground's gradient at sample `(i, j)` over `reach` samples each way (central differences,
/// one-sided at the map's edge): the slope at the scale of an octave's gullies, not of every bump.
fn gradient(field: &Heightfield, i: usize, j: usize, reach: usize) -> (f32, f32) {
    let h = &field.heights;
    let (i0, i1) = (i.saturating_sub(reach), (i + reach).min(h.nx - 1));
    let (j0, j1) = (j.saturating_sub(reach), (j + reach).min(h.nz - 1));
    let cell = field.frame.cell;
    (
        (h.get(i1, j) - h.get(i0, j)) / ((i1 - i0) as f32 * cell),
        (h.get(i, j1) - h.get(i, j0)) / ((j1 - j0) as f32 * cell),
    )
}

struct Filter<'a> {
    spec: &'a Gullies,
    octaves: Vec<Octave>,
    /// The lower of the levels, and how far above it the higher is.
    low: f32,
    span: f32,
}

/// One octave: its lattice's seed, its gully spacing and its depth, metres, and the reach of the
/// ground slope it follows, samples.
struct Octave {
    seed: u32,
    spacing: f32,
    depth: f32,
    reach: usize,
}

impl<'a> Filter<'a> {
    fn new(spec: &'a Gullies, cell: f32, seed: u64, low: f32, high: f32) -> Self {
        let mut octaves = Vec::new();
        let (mut spacing, mut depth) = (spec.spacing, spec.depth);
        for k in 0..spec.octaves {
            if spacing < MIN_SPACING * cell {
                break;
            }
            let reach = ((spacing * SLOPE_REACH / cell) as usize).max(1);
            octaves.push(Octave { seed: derive(seed, k as u64) as u32, spacing, depth, reach });
            spacing *= spec.lacunarity;
            depth *= spec.gain;
        }
        Filter { spec, octaves, low, span: high - low }
    }

    /// The height the filter adds at sample `(i, j)` of `ground`, at `(x, z)` and `h` high.
    fn offset(&self, ground: &Heightfield, i: usize, j: usize, x: f32, z: f32, h: f32) -> f32 {
        let spec = self.spec;
        // What flat ground becomes, -1 (a gully floor) to 1 (a ridge).
        let mut target = if self.span > 0.0 { clamp(2.0 * (h - self.low) / self.span - 1.0, -1.0, 1.0) } else { 0.0 };
        // The walls cut so far, which bend the slope the next octave follows.
        let (mut wx, mut wz) = (0.0f32, 0.0f32);
        // The point in the octave's lattice, and the lattice's rotation from the world.
        let (mut px, mut pz) = (x, z);
        let (mut rc, mut rs) = (1.0f32, 0.0f32);
        // How much of its depth the octave may cut.
        let mut reach = 1.0f32;
        let mut total = 0.0f32;
        for octave in &self.octaves {
            let (gx, gz) = gradient(ground, i, j, octave.reach);
            let (sx, sz) = (gx + wx, gz + wz);
            let slope = (sx * sx + sz * sz).sqrt();
            let cut = smoothstep(spec.slopes[0], spec.slopes[1], slope);
            // Ground too gentle to cut takes the target and leaves the walls as they are, without
            // working out stripes it would not use.
            let value = if cut > 0.0 {
                // Across the flow: the gradient turned a quarter.
                let (ax, az) = (-sz / slope, sx / slope);
                let (c, s) = octave.stripes(px, pz, rc * ax - rs * az, rs * ax + rc * az);
                // The walls' slope across the flow (the wave's derivative) steers the next octave.
                let wall = -octave.depth * reach * cut * std::f32::consts::TAU / octave.spacing * s;
                wx += wall * ax;
                wz += wall * az;
                lerp(target, self.profile(c, s), cut)
            } else {
                target
            };
            total += octave.depth * reach * value;
            target = value;
            reach *= lerp(cut, 1.0, spec.detail);
            // The next lattice: turned by the 3-4-5 angle (exact constants) and shifted.
            (px, pz) = (0.8 * px - 0.6 * pz + 17.13, 0.6 * px + 0.8 * pz - 31.71);
            (rc, rs) = (0.8 * rc - 0.6 * rs, 0.6 * rc + 0.8 * rs);
        }
        total
    }

    /// The cross-section at a mixed (cos, sin) pair: the cosine, drawn towards knife-edge ridges
    /// and V-shaped floors, scaled by the pair's length (so it fades where the waves cancel).
    fn profile(&self, c: f32, s: f32) -> f32 {
        let length = (c * c + s * s).sqrt();
        if length <= 0.0 {
            return 0.0;
        }
        let u = c / length;
        // `|sin|` and `|cos|` of half the phase: kinked at the ridge line and the floor line.
        let ridge = 1.0 - 2.0 * max(0.0, (1.0 - u) * 0.5).sqrt();
        let crease = 2.0 * max(0.0, (1.0 + u) * 0.5).sqrt() - 1.0;
        length * (u + self.spec.ridges * (ridge - u) + self.spec.creases * (crease - u))
    }
}

impl Octave {
    /// The octave's wave at a lattice point `(px, pz)` across the unit direction `(ax, az)` (in
    /// the lattice's frame): the four nearest cells' (cos, sin) pairs, mixed, then normalised
    /// as [`NORMALISE_ABOVE`] says.
    fn stripes(&self, px: f32, pz: f32, ax: f32, az: f32) -> (f32, f32) {
        let size = self.spacing * CELL;
        // Cell `(i, j)`'s centre is at `((i + ½)·size, (j + ½)·size)`.
        let (u, v) = (px / size - 0.5, pz / size - 0.5);
        let (u0, v0) = (u.floor(), v.floor());
        let (wu, wv) = (fade(u - u0), fade(v - v0));
        let (i0, j0) = (u0 as i32, v0 as i32);
        let (mut c, mut s) = (0.0f32, 0.0f32);
        for (di, dj, weight) in
            [(0, 0, (1.0 - wu) * (1.0 - wv)), (1, 0, wu * (1.0 - wv)), (0, 1, (1.0 - wu) * wv), (1, 1, wu * wv)]
        {
            let (i, j) = (i0.wrapping_add(di), j0.wrapping_add(dj));
            let hash = hash2(self.seed, i, j);
            // The cell's phase (high bits) and its own spacing about the octave's (low bits), so
            // gullies are neither in step nor evenly spaced from cell to cell.
            let phase = (hash >> 8) as f32 * (1.0 / 16_777_216.0);
            let spread = (hash & 0xFF) as f32 * (2.0 / 255.0) - 1.0;
            let spacing = self.spacing * (1.0 + SPACING_SPREAD * spread);
            let (ox, oz) = (px - (i as f32 + 0.5) * size, pz - (j as f32 + 0.5) * size);
            let t = (ox * ax + oz * az) / spacing + phase;
            let (sin, cos) = sin_cos_turns(t);
            c += weight * cos;
            s += weight * sin;
        }
        let k = 1.0 / max((c * c + s * s).sqrt(), NORMALISE_ABOVE);
        (c * k, s * k)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::grid::Frame;
    use crate::recipe::{Gullies, Hydraulic, Recipe};
    use crate::tests::valley_json;
    use crate::{Land, erosion};

    /// The test valley with its water working by gullies instead of droplets.
    fn with_gullies(gullies: serde_json::Value) -> Recipe {
        let mut value = valley_json();
        value["erosion"]["hydraulic"] = json!({ "gullies": gullies });
        Recipe::from_value(value).unwrap()
    }

    #[test]
    fn a_recipe_has_droplets_or_gullies_never_both() {
        let droplets = Recipe::from_value(valley_json()).unwrap();
        assert!(matches!(droplets.erosion.hydraulic, Some(Hydraulic::Droplets(_))));
        let gullies = with_gullies(json!({ "spacing": 16, "depth": 2 }));
        assert!(matches!(gullies.erosion.hydraulic, Some(Hydraulic::Gullies(_))));
        assert_ne!(droplets.fingerprint(), gullies.fingerprint());
        assert_ne!(Land::shape(&droplets, 3).ground, Land::shape(&gullies, 3).ground);
        let mut both = valley_json();
        both["erosion"]["hydraulic"]["gullies"] = json!({ "spacing": 16 });
        assert!(Recipe::from_value(both).is_err());
    }

    #[test]
    fn gullies_cut_slopes_and_leave_flat_ground_alone() {
        // A plane tilted along x (steep) beside a flat strip: gullies across the tilt, none on the flat.
        let frame = Frame::centred([96.0, 96.0], 1.0);
        let mut field = crate::Heightfield::flat(frame, 0.0);
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                let [x, _] = frame.position(i, j);
                field.heights.set(i, j, if x < 0.0 { 0.0 } else { x });
            }
        }
        let before = field.clone();
        let spec = Gullies { spacing: 12.0, depth: 2.0, levels: Some([0.0, 0.0]), ..Gullies::default() };
        super::carve(&mut field, &spec, 9);
        let delta = |i: usize, j: usize| field.heights.get(i, j) - before.heights.get(i, j);
        // On the slope, the offset swings both ways along a contour (across the flow), by up to the depths summed.
        let i = frame.nx * 3 / 4;
        let along: Vec<f32> = (0..frame.nz).map(|j| delta(i, j)).collect();
        let (lo, hi) = along.iter().fold((f32::MAX, f32::MIN), |(a, b), &d| (a.min(d), b.max(d)));
        assert!(lo < -1.0 && hi > 1.0, "{lo}..{hi}");
        assert!(lo >= -4.0 && hi <= 4.0, "{lo}..{hi}");
        // Far into the flat (levels equal: flat ground stays where it is), nothing moves.
        for j in 0..frame.nz {
            assert_eq!(delta(5, j), 0.0);
        }
    }

    #[test]
    fn every_octave_too_fine_for_the_samples_is_left_out() {
        let recipe = with_gullies(json!({ "spacing": 2, "depth": 2 }));
        let mut a = crate::shape::shape(&recipe, Frame::centred(recipe.size, recipe.cell), 5, None);
        let b = a.clone();
        erosion::gullies(&mut a, &recipe.erosion, 5);
        assert_eq!(a, b);
    }

    #[test]
    fn a_bad_gully_field_is_an_error() {
        let bad = |gullies: serde_json::Value| {
            let mut value = valley_json();
            value["erosion"]["hydraulic"] = json!({ "gullies": gullies });
            Recipe::from_value(value).unwrap_err()
        };
        assert!(bad(json!({ "spacing": 16, "lacunarity": 1.5 })).contains("lacunarity"));
        assert!(bad(json!({ "spacing": 16, "levels": [10, 2] })).contains("levels"));
        assert!(!bad(json!({ "spacng": 16 })).is_empty());
    }
}
