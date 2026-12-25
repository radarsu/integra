//! What the ground is: moisture from water and terrain, then zones by first-matching rule.

use integra_math::ease::smoothstep;

use crate::climate::Climate;
use crate::course::Course;
use crate::grid::{Frame, Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp01, derive, max, min, salt, within};
use crate::recipe::{Moisture, RampSpec, Recipe, Zone};
use crate::water::Hydrology;

/// Moisture, 0..1, per sample.
///
/// `climate`: the recipe's climate and its rain over the map ([`crate::climate::rain_over`]), if it
/// has one: wetter where more rain falls.
pub fn moisture(
    spec: &Moisture,
    ground: &Heightfield,
    slope: &Grid<f32>,
    water: &Hydrology,
    climate: Option<(&Climate, &Grid<f32>)>,
    seed: u64,
) -> Grid<f32> {
    let frame = ground.frame;
    let noise = Fractal::fbm(derive(seed, salt("moisture")) as u32, 4);
    let mut m = Grid::new(frame.nx, frame.nz, 0.0f32);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let index = m.index(i, j);
            let [x, z] = frame.position(i, j);
            let mut v = spec.base;
            v += spec.flow.weight * min(1.0, (water.flow.data[index] / spec.flow.reach).sqrt());
            let near = if water.lake.data[index] != 0 {
                1.0
            } else {
                clamp01(1.0 - water.shore.data[index] / spec.water.reach)
            };
            v += spec.water.weight * near;
            v += spec.noise.amount * noise.sample(x / spec.noise.scale, z / spec.noise.scale);
            if let Some((c, rain)) = climate {
                v += crate::climate::moisture_shift(c, rain.data[index]);
            }
            v -= spec.altitude.amount * smoothstep(spec.altitude.from, spec.altitude.to, ground.heights.data[index]);
            v -= spec.slope.amount * smoothstep(spec.slope.from, spec.slope.to, slope.data[index]);
            m.data[index] = clamp01(v);
        }
    }
    for _ in 0..spec.smooth {
        m = blur(&m);
    }
    m
}

/// One 3×3 box-blur pass (edges average what they have).
pub fn blur(grid: &Grid<f32>) -> Grid<f32> {
    let mut out = grid.clone();
    for j in 0..grid.nz {
        for i in 0..grid.nx {
            let (mut sum, mut count) = (0.0f32, 0.0f32);
            for b in j.saturating_sub(1)..=(j + 1).min(grid.nz - 1) {
                for a in i.saturating_sub(1)..=(i + 1).min(grid.nx - 1) {
                    sum += grid.get(a, b);
                    count += 1.0;
                }
            }
            out.set(i, j, sum / if integra_kernel::fault!("terrain.blur_edges_over_nine") { 9.0 } else { count });
        }
    }
    out
}

/// The lay of the land: what zones' rules ask of every sample of it.
pub struct Lay<'a> {
    pub ground: &'a Heightfield,
    pub slope: &'a Grid<f32>,
    pub moisture: &'a Grid<f32>,
    pub water: &'a Hydrology,
    pub course: Option<&'a Course>,
    /// How much of every sample is cut into terraces ([`crate::shape::late`]).
    pub terraced: Option<&'a Grid<f32>>,
}

/// The zone index of every sample.
pub fn classify(recipe: &Recipe, lay: &Lay, seed: u64) -> Grid<u8> {
    let Lay { ground, slope, moisture, water, course, terraced } = *lay;
    let frame = ground.frame;
    let rules = &recipe.zones.rules;
    let jitter = recipe.zones.jitter.as_ref();
    let path = course.and_then(|c| c.path_distance.as_ref());
    let beyond = course.map(|c| &c.beyond);
    let views = course.and_then(|c| c.view.as_ref());
    let a = Fractal::fbm(derive(seed, salt("zone jitter a")) as u32, 3);
    let b = Fractal::fbm(derive(seed, salt("zone jitter b")) as u32, 3);
    // Painted zones are a later stage's to write; the fallback is the last one the classifier
    // may pick.
    let fallback = rules.iter().rposition(|r| !r.painted).expect("validated: a zone that is not painted");
    let mut zones = Grid::new(frame.nx, frame.nz, 0u8);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let index = zones.index(i, j);
            let [x, z] = frame.position(i, j);
            let (mut height, mut steep, mut wet, mut shore) =
                (ground.heights.data[index], slope.data[index], moisture.data[index], water.shore.data[index]);
            let (mut off_path, mut waver) = (0.0, 0.0);
            if let Some(jitter) = jitter {
                let (u, v) = (x / jitter.scale, z / jitter.scale);
                let (na, nb) = (a.sample(u, v), b.sample(u, v));
                height += jitter.height * na;
                steep = max(steep + jitter.slope * nb, 0.0);
                wet += jitter.moisture * nb;
                (off_path, waver) = (jitter.path * nb, jitter.floor * na);
                if water.lake.data[index] == 0 {
                    // Only on land: the waterline itself stays where the water is.
                    shore = max(shore + jitter.shore * na, 0.0);
                }
            }
            let trail = path.map_or(f32::MAX, |p| max(p.data[index] + off_path, 0.0));
            let floor = beyond.map_or(f32::MAX, |b| b.data[index]) + waver;
            let view = views.map_or(f32::MAX, |v| v.data[index]) + waver;
            let terraced = terraced.map_or(0.0, |t| t.data[index]);
            let water = water.lake.data[index] != 0;
            let sample =
                Sample { height, slope: steep, moisture: wet, shore, path: trail, floor, view, terraced, water };
            let zone = rules.iter().position(|r| !r.painted && sample.matches(r)).unwrap_or(fallback);
            zones.data[index] = zone as u8;
        }
    }
    zones
}

struct Sample {
    height: f32,
    slope: f32,
    moisture: f32,
    shore: f32,
    path: f32,
    floor: f32,
    view: f32,
    terraced: f32,
    water: bool,
}

impl Sample {
    fn matches(&self, zone: &Zone) -> bool {
        zone.water.is_none_or(|w| w == self.water)
            && zone.height.is_none_or(|r| within(self.height, r))
            && zone.slope.is_none_or(|r| within(self.slope, r))
            && zone.moisture.is_none_or(|r| within(self.moisture, r))
            && zone.shore.is_none_or(|r| within(self.shore, r))
            && zone.path.is_none_or(|r| within(self.path, r))
            && zone.floor.is_none_or(|r| within(self.floor, r))
            && zone.view.is_none_or(|r| within(self.view, r))
            && zone.terraced.is_none_or(|r| within(self.terraced, r))
    }
}

/// `along` of row `j` without a course: 0 at the +Z edge to 1 at the -Z edge.
pub fn along_z(frame: Frame, j: usize) -> f32 {
    if frame.nz < 2 { 0.0 } else { 1.0 - j as f32 / (frame.nz - 1) as f32 }
}

/// The ramp at every sample (see [`RampSpec`]).
pub fn ramp(spec: &RampSpec, frame: Frame, course: Option<&Course>, seed: u64) -> Grid<f32> {
    let noise = Fractal::fbm(derive(seed, salt("ramp")) as u32, 3);
    let mut along = Grid::new(frame.nx, frame.nz, 0.0f32);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let k = along.index(i, j);
            along.data[k] = course.map_or_else(|| along_z(frame, j), |c| c.along.data[k]);
        }
    }
    let r = (spec.smooth / frame.cell).round() as usize;
    if r > 0 {
        // Twice over, rows then columns: near enough a bell, with no corner of a box in it.
        for _ in 0..2 {
            box_rows(&mut along.data, frame.nx, frame.nz, r);
            box_columns(&mut along.data, frame.nx, frame.nz, r);
        }
    }
    let mut out = Grid::new(frame.nx, frame.nz, 0.0f32);
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let k = out.index(i, j);
            let [x, z] = frame.position(i, j);
            let wander = spec.noise.as_ref().map_or(0.0, |n| n.amount * noise.sample(x / n.scale, z / n.scale));
            let a = along.data[k] + wander;
            out.data[k] = if spec.to > spec.from {
                smoothstep(spec.from, spec.to, a)
            } else if a >= spec.from {
                1.0
            } else {
                0.0
            };
        }
    }
    out
}

/// Each row of `data` (`nx` by `nz`) replaced by its mean within `r` samples (cut at its ends).
fn box_rows(data: &mut [f32], nx: usize, nz: usize, r: usize) {
    let mut line = vec![0.0f32; nx];
    for j in 0..nz {
        line.copy_from_slice(&data[j * nx..(j + 1) * nx]);
        box_line(&line, r, &mut data[j * nx..(j + 1) * nx], 1);
    }
}

/// Each column of `data` (`nx` by `nz`) replaced by its mean within `r` samples.
fn box_columns(data: &mut [f32], nx: usize, nz: usize, r: usize) {
    let mut line = vec![0.0f32; nz];
    for i in 0..nx {
        for (j, v) in line.iter_mut().enumerate() {
            *v = data[j * nx + i];
        }
        box_line(&line, r, &mut data[i..], nx);
    }
}

/// The mean of `line` within `r` of each place (cut at its ends) into `out`, every `stride`th.
fn box_line(line: &[f32], r: usize, out: &mut [f32], stride: usize) {
    let n = line.len();
    // Sums from the line's start in f64 (basic IEEE operations, so the same everywhere): each
    // window's sum the difference of two, with no rounding carried along the line in f32.
    let mut prefix = vec![0.0f64; n + 1];
    for (k, &v) in line.iter().enumerate() {
        prefix[k + 1] = prefix[k] + v as f64;
    }
    for k in 0..n {
        let (a, b) = (k.saturating_sub(r), (k + r).min(n - 1));
        out[k * stride] = ((prefix[b + 1] - prefix[a]) / (b - a + 1) as f64) as f32;
    }
}
