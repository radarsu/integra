//! The ground: noise layers and the border before weathering, basins carved after it (so
//! sediment does not fill them in).
//!
//! The shaped field is evaluated a row of samples at a time: each noise field is sampled for the
//! whole row at once ([`Fractal::sample_many`], [`Warp::apply_many`]), so the work vectorises,
//! while every sample's arithmetic is the one-at-a-time evaluation's, to the bit. A layer's value
//! is only evaluated where its mask lets it through.

use integra_kernel::Random;
use integra_math::ease::smoothstep;

use crate::course::Course;
use crate::ecology::band;
use crate::grid::{Frame, Grid, Heightfield};
use crate::noise::{Fractal, Octaves, Warp};
use crate::num::{clamp01, derive, lerp, max, min, salt, turns, within};
use crate::pace::ByAlong;
use crate::recipe::{Edges, Layer, Lobes, Mask, Op, Recipe, Terraces};
use crate::water::drainage;

/// Over how much of a course's walls' width the map's border rises from the edge of a floor that runs
/// near it.
const FOOT: f32 = 0.5;

/// The shaped ground of a recipe before weathering: layers, then edges, then the course's
/// profile.
pub fn shape(recipe: &Recipe, frame: Frame, seed: u64, course: Option<&Course>) -> Heightfield {
    let shape = &recipe.shape;
    let mut field = Heightfield::flat(frame, shape.base);
    let border = shape.edges.as_ref().map(|e| Border::new(e, frame, seed, course));
    let layers: Vec<LayerField> = shape.layers.iter().map(|l| LayerField::new(l, seed)).collect();
    let mut row = Row::new(frame);

    for j in 0..frame.nz {
        let span = j * frame.nx..(j + 1) * frame.nx;
        row.start(frame, j, course);
        row.h.fill(shape.base);
        closeness_many(border.as_ref(), course, &mut row, j);
        for layer in &layers {
            layer.apply_many(&mut row, shape.base);
        }
        if let Some(b) = &border {
            for (h, &edge) in row.h.iter_mut().zip(&row.edge) {
                *h += b.height * edge;
            }
        }
        if let Some(c) = course {
            for (h, &profile) in row.h.iter_mut().zip(&c.profile.data[span.clone()]) {
                *h += profile;
            }
        }
        field.heights.data[span].copy_from_slice(&row.h);
    }
    field
}

/// Closeness to the border or, with a course, to the walls beyond its floor (whichever is
/// nearer), into `row.edge`: 1 at the border or `edges.width` out from the floor's edge, 0 in (and 0
/// everywhere without a border). A floor that runs near the border stays a floor: the border rises
/// from its edge, over [`FOOT`] of the walls' width.
fn closeness_many(border: Option<&Border>, course: Option<&Course>, row: &mut Row, j: usize) {
    let Some(b) = border else {
        row.edge.fill(0.0);
        return;
    };
    b.closeness_many(row);
    if let Some(c) = course {
        let n = row.x.len();
        let across = j * n..(j + 1) * n;
        for (k, (&beyond, &along)) in c.beyond.data[across.clone()].iter().zip(&c.along.data[across]).enumerate() {
            let width = max(row.width[k] * b.walls.as_ref().map_or(1.0, |w| w.at(along)), 1e-3);
            let border = row.edge[k] * smoothstep(0.0, FOOT * width, beyond);
            row.edge[k] = max(border, smoothstep(0.0, width, beyond));
        }
    }
}

/// After weathering: the course's steps, the late layers and the terraces, in that order, so
/// their edges stay sharp. How much of every sample the terraces cut, 0..1, if there are any.
pub fn late(field: &mut Heightfield, recipe: &Recipe, seed: u64, course: Option<&Course>) -> Option<Grid<f32>> {
    let shape = &recipe.shape;
    let frame = field.frame;
    if let Some(c) = course {
        for (h, step) in field.heights.data.iter_mut().zip(&c.steps.data) {
            *h += step;
        }
    }
    if shape.late.is_empty() && shape.terraces.is_empty() {
        return None;
    }
    let border = shape.edges.as_ref().map(|e| Border::new(e, frame, seed, course));
    let layers: Vec<LayerField> = shape.late.iter().map(|l| LayerField::new(l, seed)).collect();
    let terraces: Vec<(&Terraces, Option<LayerField>)> =
        shape.terraces.iter().map(|t| (t, t.mask.as_ref().map(|m| LayerField::masked(&t.name, m, seed)))).collect();
    let before = field.clone();
    let mut cut = (!shape.terraces.is_empty()).then(|| Grid::new(frame.nx, frame.nz, 0.0f32));
    // Where farmers would cut each terrace (its `tread` and `above`), read off the ground before
    // them; the floor found once for all of them.
    let mut floor = None;
    let fits: Vec<Option<Vec<f32>>> = shape.terraces.iter().map(|t| fit(t, &before, &mut floor)).collect();
    let mut row = Row::new(frame);
    for j in 0..frame.nz {
        let span = j * frame.nx..(j + 1) * frame.nx;
        row.start(frame, j, course);
        row.h.copy_from_slice(&field.heights.data[span.clone()]);
        closeness_many(border.as_ref(), course, &mut row, j);
        for layer in &layers {
            layer.apply_many(&mut row, shape.base);
        }
        for ((t, mask), fit) in terraces.iter().zip(&fits) {
            match mask {
                Some(m) => m.mask_many(&mut row),
                None => row.mask.fill(1.0),
            }
            if let Some(fit) = fit {
                for (m, f) in row.mask.iter_mut().zip(&fit[span.clone()]) {
                    *m = clamp01(*m) * f;
                }
            }
            for i in 0..frame.nx {
                let h = row.h[i];
                if t.height.is_some_and(|r| !within(h, r)) {
                    continue;
                }
                let m = clamp01(row.mask[i]);
                if m <= 0.0 {
                    continue;
                }
                // Never below the lowest ground terraced: what lies between it and the first
                // step over it is the bottom tread, not a trench cut down to the step under it.
                let stepped = terrace(t, h, before.slope(i, j));
                let stepped = t.height.map_or(stepped, |[low, _]| max(stepped, low));
                row.h[i] = lerp(h, stepped, m);
                if let Some(cut) = &mut cut {
                    let k = j * frame.nx + i;
                    cut.data[k] = max(cut.data[k], m);
                }
            }
        }
        field.heights.data[span].copy_from_slice(&row.h);
    }
    cut
}

/// How much of each sample terrace `t` may cut, 0..1, where it has a `tread` or an `above` (see
/// [`Terraces`]), read off the ground `before` it; `floor` keeps the height above the floor once
/// found.
fn fit(t: &Terraces, before: &Heightfield, floor: &mut Option<Vec<f32>>) -> Option<Vec<f32>> {
    if t.tread.is_none() && t.above.is_none() {
        return None;
    }
    let frame = before.frame;
    let (nx, nz, cell) = (frame.nx, frame.nz, frame.cell);
    let h = &before.heights.data;
    let mut out = vec![1.0f32; nx * nz];
    if let Some([least, full]) = t.tread {
        // The slope across a whole tread, not the ground's every ripple.
        let r = ((full * 0.5 / cell).round() as usize).max(1);
        let (steep, gentle) = (t.step / least, t.step / full);
        for j in 0..nz {
            let (j0, j1) = (j.saturating_sub(r), (j + r).min(nz - 1));
            for i in 0..nx {
                let (i0, i1) = (i.saturating_sub(r), (i + r).min(nx - 1));
                let gx = if i1 > i0 { (h[j * nx + i1] - h[j * nx + i0]) / ((i1 - i0) as f32 * cell) } else { 0.0 };
                let gz = if j1 > j0 { (h[j1 * nx + i] - h[j0 * nx + i]) / ((j1 - j0) as f32 * cell) } else { 0.0 };
                out[j * nx + i] = 1.0 - smoothstep(gentle, steep, (gx * gx + gz * gz).sqrt());
            }
        }
    }
    if let Some(b) = t.above {
        let above = floor.get_or_insert_with(|| {
            let r = ((crate::habitat::FLOOR_REACH / cell).round() as usize).max(1);
            crate::habitat::above_floor(h, nx, nz, r)
        });
        for (f, &a) in out.iter_mut().zip(above.iter()) {
            *f *= band(b, a);
        }
    }
    Some(out)
}

/// `h` cut into a terrace's steps on ground of `slope`: flat treads, risers, and a lip round each
/// tread's outer edge (see [`Terraces`]).
fn terrace(t: &Terraces, h: f32, slope: f32) -> f32 {
    let u = h / t.step;
    let k = u.floor();
    let f = u - k;
    let tread = k * t.step;
    if f >= 1.0 - t.riser {
        return tread + t.step * smoothstep(1.0 - t.riser, 1.0, f);
    }
    // The lip's reach in metres is this share of a step's height on ground this steep.
    let lip = clamp01(t.lip_width * slope / t.step);
    if t.lip > 0.0 && f < lip { tread + t.lip * (1.0 - smoothstep(lip * 0.5, lip, f)) } else { tread }
}

/// One row of samples under evaluation, with working space reused from row to row.
struct Row {
    /// World positions of the row's samples.
    x: Vec<f32>,
    z: Vec<f32>,
    /// Heights combined so far.
    h: Vec<f32>,
    /// Closeness to the border, or to the course's walls (0 without a border).
    edge: Vec<f32>,
    /// The (wobbled) width the border's closeness is measured over.
    width: Vec<f32>,
    /// The signed distance to the course's line (0 without a course).
    line: Vec<f32>,
    /// How far out of the nearest view's ground (`Course::view`; far without one).
    view: Vec<f32>,
    /// The current layer's mask per sample.
    mask: Vec<f32>,
    /// The samples the current layer's mask lets through, and its value at each, in that order.
    live: Vec<usize>,
    value: Vec<f32>,
    /// Noise coordinates (the batched samplers consume them).
    u: Vec<f32>,
    v: Vec<f32>,
}

impl Row {
    fn new(frame: Frame) -> Row {
        let n = frame.nx;
        let x = (0..n).map(|i| frame.position(i, 0)[0]).collect();
        let row = || vec![0.0f32; n];
        Row {
            x,
            z: row(),
            h: row(),
            edge: row(),
            width: row(),
            line: row(),
            view: vec![crate::view::FAR; n],
            mask: row(),
            live: Vec::with_capacity(n),
            value: row(),
            u: row(),
            v: row(),
        }
    }

    /// Ready the row for row `j` of the frame: its positions and its distances to `course`'s line.
    fn start(&mut self, frame: Frame, j: usize, course: Option<&Course>) {
        self.z.fill(frame.position(0, j)[1]);
        match course {
            Some(c) => self.line.copy_from_slice(&c.across.data[j * frame.nx..(j + 1) * frame.nx]),
            None => self.line.fill(0.0),
        }
        if let Some(view) = course.and_then(|c| c.view.as_ref()) {
            self.view.copy_from_slice(&view.data[j * frame.nx..(j + 1) * frame.nx]);
        }
    }
}

struct LayerField<'a> {
    spec: Option<&'a Layer>,
    mask_spec: Option<&'a Mask>,
    noise: Fractal,
    warp: Option<Warp>,
    mask: Option<Fractal>,
    mask_warp: Option<Warp>,
}

impl<'a> LayerField<'a> {
    fn new(spec: &'a Layer, seed: u64) -> Self {
        let layer_seed = derive(seed, salt(&spec.name));
        let region = spec.mask.as_ref().and_then(|m| m.region.as_deref()).unwrap_or(&spec.name);
        let region_seed = derive(seed, salt(region));
        let octaves = Octaves { count: spec.octaves, lacunarity: spec.lacunarity, gain: spec.gain };
        LayerField {
            spec: Some(spec),
            mask_spec: spec.mask.as_ref(),
            noise: Fractal::new(layer_seed as u32, spec.noise, octaves),
            warp: spec.warp.as_ref().map(|w| Warp::new((layer_seed >> 32) as u32, w.octaves, w.scale, w.amount)),
            mask: spec
                .mask
                .as_ref()
                .filter(|m| m.scale.is_some())
                .map(|m| Fractal::fbm(derive(region_seed, salt("mask")) as u32, m.octaves)),
            mask_warp: spec.mask.as_ref().and_then(|m| mask_warp(m, region_seed)),
        }
    }

    /// Only a mask (a terrace's), its region named `name` unless it names one.
    fn masked(name: &str, spec: &'a Mask, seed: u64) -> Self {
        let region = spec.region.as_deref().unwrap_or(name);
        let region_seed = derive(seed, salt(region));
        LayerField {
            spec: None,
            mask_spec: Some(spec),
            noise: Fractal::fbm(0, 1),
            warp: None,
            mask: spec.scale.map(|_| Fractal::fbm(derive(region_seed, salt("mask")) as u32, spec.octaves)),
            mask_warp: mask_warp(spec, region_seed),
        }
    }

    /// The row's heights with this layer applied, `base` the shape's base height.
    fn apply_many(&self, row: &mut Row, base: f32) {
        let op = self.spec.expect("a layer").op;
        self.mask_many(row);
        // A NaN mask is not skipped, as `mask <= 0.0` is false for it.
        row.live.clear();
        row.live.extend((0..row.x.len()).filter(|&i| row.mask[i] > 0.0 || row.mask[i].is_nan()));
        self.value_many(row);
        for (k, &i) in row.live.iter().enumerate() {
            let (mask, value, h) = (row.mask[i], row.value[k], row.h[i]);
            row.h[i] = match op {
                Op::Add => h + value * mask,
                Op::Max => h + mask * (max(h, base + value) - h),
                Op::Min => h + mask * (min(h, base + value) - h),
            };
        }
    }

    /// The layer's value at the row's live samples, into `row.value` in their order: its
    /// coordinates warped where the layer warps, its noise scaled by `amplitude` after `bias`.
    fn value_many(&self, row: &mut Row) {
        let spec = self.spec.expect("a layer");
        let n = row.live.len();
        for (k, &i) in row.live.iter().enumerate() {
            row.u[k] = row.x[i];
            row.v[k] = row.z[i];
        }
        let (u, v) = (&mut row.u[..n], &mut row.v[..n]);
        if let Some(warp) = &self.warp {
            warp.apply_many(u, v);
        }
        let scale = spec.scale;
        for (u, v) in u.iter_mut().zip(v.iter_mut()) {
            *u /= scale;
            *v /= scale;
        }
        let value = &mut row.value[..n];
        self.noise.sample_many(u, v, value);
        let (amplitude, bias) = (spec.amplitude, spec.bias);
        for value in value {
            *value = amplitude * (*value + bias);
        }
    }

    /// The mask at every sample of the row, into `row.mask` (1 where there is no mask): the
    /// region noise thresholded by `from`..`to`, pushed up by closeness to the border or walls
    /// (the layer gathers towards the edge but still follows the noise there: passes between
    /// mountains, spurs reaching in), to the map's centre, to the course's line and to its views, then weighed by
    /// the band of the ground's height it asks for.
    fn mask_many(&self, row: &mut Row) {
        let Some(spec) = self.mask_spec else {
            row.mask.fill(1.0);
            return;
        };
        match (&self.mask, spec.scale) {
            (Some(noise), Some(scale)) => {
                let n = row.x.len();
                row.u[..n].copy_from_slice(&row.x);
                row.v[..n].copy_from_slice(&row.z);
                if let Some(warp) = &self.mask_warp {
                    warp.apply_many(&mut row.u[..n], &mut row.v[..n]);
                }
                for k in 0..n {
                    row.u[k] /= scale;
                    row.v[k] /= scale;
                }
                noise.sample_many(&mut row.u, &mut row.v, &mut row.mask);
                for k in 0..row.x.len() {
                    let pushed = row.mask[k]
                        + spec.edge * row.edge[k]
                        + centre(spec, row.x[k], row.z[k])
                        + near_line(spec, row.line[k])
                        + near_view(spec, row.view[k]);
                    row.mask[k] = smoothstep(spec.from, spec.to, pushed);
                }
            }
            _ => {
                for k in 0..row.x.len() {
                    row.mask[k] = spec.edge * row.edge[k]
                        + centre(spec, row.x[k], row.z[k])
                        + near_line(spec, row.line[k])
                        + near_view(spec, row.view[k]);
                }
            }
        }
        if spec.invert {
            for m in &mut row.mask {
                *m = 1.0 - *m;
            }
        }
        if let Some(b) = spec.height {
            for (m, &h) in row.mask.iter_mut().zip(&row.h) {
                *m *= band(b, h);
            }
        }
    }
}

/// The warp a mask's region noise is read through, if it asks for one (seeded by its region, so
/// masks sharing a region and a warp cover the same ground).
fn mask_warp(spec: &Mask, region_seed: u64) -> Option<Warp> {
    let seed = derive(region_seed, salt("mask warp"));
    spec.warp.as_ref().map(|w| Warp::new(seed as u32, w.octaves, w.scale, w.amount))
}

/// A mask's push towards the map's centre (or its `at`) at `(x, z)`: its weight there, none at its
/// reach.
/// And its `outline`'s: its weight inside the shape, none `reach` past its line.
#[inline]
fn centre(spec: &Mask, x: f32, z: f32) -> f32 {
    let [ax, az] = spec.at.unwrap_or([0.0, 0.0]);
    let (dx, dz) = (x - ax, z - az);
    let d = (dx * dx + dz * dz).sqrt();
    let centre = spec.centre.map_or(0.0, |[weight, reach]| weight * (1.0 - smoothstep(0.0, max(reach, 1e-3), d)));
    let outline = spec.outline.as_ref().map_or(0.0, |o| {
        let line = o.radius(turns(-dz, dx));
        o.weight * (1.0 - smoothstep(line - o.reach, line + o.reach, d))
    });
    centre + outline
}

/// A mask's push towards the course's line, `line` the signed distance to it: its weight on the
/// line, none at its reach.
#[inline]
fn near_line(spec: &Mask, line: f32) -> f32 {
    spec.line.map_or(0.0, |[weight, reach]| {
        let d = if line < 0.0 { -line } else { line };
        weight * (1.0 - smoothstep(0.0, max(reach, 1e-3), d))
    })
}

/// A mask's push towards the ground of a view, `out` the distance out of it: its weight on it, none at its
/// reach.
#[inline]
fn near_view(spec: &Mask, out: f32) -> f32 {
    spec.view.map_or(0.0, |[weight, reach]| weight * (1.0 - smoothstep(0.0, max(reach, 1e-3), out)))
}

/// Closeness to the map's edge, 1 at the edge to 0 at `width` in. With a wobble, both the width
/// and the line it is measured from meander (a domain warp), so the border never reads as the
/// square it is.
struct Border {
    height: f32,
    width: f32,
    bounds: [f32; 4],
    sides: [f32; 4],
    wobble: Option<(Fractal, Warp, f32, f32)>,
    /// What the width a course's walls rise over is multiplied by along it (its stretches).
    walls: Option<ByAlong>,
}

impl Border {
    fn new(edges: &Edges, frame: Frame, seed: u64, course: Option<&Course>) -> Self {
        let seed = derive(seed, salt("edges"));
        Border {
            height: edges.height,
            width: edges.width,
            bounds: frame.bounds(),
            sides: edges.sides,
            walls: course.filter(|c| !c.pace.laid.is_empty()).map(|c| ByAlong::new(&c.line, &c.pace.walls)),
            wobble: edges.wobble.as_ref().map(|w| {
                let warp = Warp::new((seed >> 32) as u32, 3, w.scale, w.amount * edges.width * 0.5);
                (Fractal::fbm(seed as u32, 3), warp, w.scale, w.amount)
            }),
        }
    }

    /// The closeness at every sample of the row, into `row.edge`, and the (wobbled) width it is
    /// measured over there, into `row.width`.
    fn closeness_many(&self, row: &mut Row) {
        let n = row.x.len();
        match &self.wobble {
            Some((noise, warp, scale, amount)) => {
                for k in 0..n {
                    row.u[k] = row.x[k] / scale;
                    row.v[k] = row.z[k] / scale;
                }
                noise.sample_many(&mut row.u, &mut row.v, &mut row.width);
                for w in &mut row.width {
                    *w = self.width * (1.0 + amount * *w);
                }
                row.u.copy_from_slice(&row.x);
                row.v.copy_from_slice(&row.z);
                warp.apply_many(&mut row.u, &mut row.v);
                for k in 0..n {
                    row.edge[k] = self.closeness(row.u[k], row.v[k], row.width[k]);
                }
            }
            None => {
                row.width.fill(self.width);
                for k in 0..n {
                    row.edge[k] = self.closeness(row.x[k], row.z[k], self.width);
                }
            }
        }
    }

    /// Closeness at a (displaced) point for a border `width` wide there: to the nearest side,
    /// each side's by its share of the border (`Edges::sides`), the most of them.
    #[inline]
    fn closeness(&self, x: f32, z: f32, width: f32) -> f32 {
        let [x0, z0, x1, z1] = self.bounds;
        let width = max(width, 1e-3);
        let near = |d: f32| 1.0 - smoothstep(0.0, width, max(0.0, d));
        if self.sides == [1.0; 4] {
            return near(min(min(x - x0, x1 - x), min(z - z0, z1 - z)));
        }
        let [west, east, north, south] = self.sides;
        max(max(west * near(x - x0), east * near(x1 - x)), max(north * near(z - z0), south * near(z1 - z)))
    }
}

/// Carve a recipe's basins: bowls pulled down towards a level below their centre, with
/// irregular rims, where the ground is low and gentle enough.
pub fn carve_basins(field: &mut Heightfield, basins: &crate::recipe::Basins, seed: u64) {
    let frame = field.frame;
    let mut rng = Random::seeded(derive(seed, salt("basins")));
    let span = basins.count[1] - basins.count[0] + 1;
    let count = basins.count[0] + rng.below(span);
    let [x0, z0, x1, z1] = frame.bounds();
    let margin = basins.edge_margin;
    let mut centres: Vec<[f32; 2]> = Vec::new();
    let rim = Fractal::fbm(derive(seed, salt("basin rims")) as u32, 3);
    // With `drained`: the samples where the land's water gathers that much, in row order, each
    // basin's centre drawn from them.
    let gathering: Vec<usize> = if basins.drained > 0.0 {
        let flow = drainage(&field.heights, frame.cell * frame.cell, None).flow;
        (0..flow.len()).filter(|&k| flow.data[k] >= basins.drained).collect()
    } else {
        Vec::new()
    };

    for _ in 0..count {
        let radius = rng.range(basins.radius[0], basins.radius[1]);
        let depth = rng.range(basins.depth[0], basins.depth[1]);
        let mut chosen = None;
        for _ in 0..400 {
            let [x, z] = if basins.drained > 0.0 {
                if gathering.is_empty() {
                    break;
                }
                let (i, j) = field.heights.coords(gathering[rng.below(gathering.len() as u32) as usize]);
                frame.position(i, j)
            } else {
                [rng.range(x0 + margin, x1 - margin), rng.range(z0 + margin, z1 - margin)]
            };
            if x < x0 + margin || x > x1 - margin || z < z0 + margin || z > z1 - margin {
                continue;
            }
            let (i, j) = frame.nearest(x, z);
            let far_enough = centres.iter().all(|c| {
                let (dx, dz) = (c[0] - x, c[1] - z);
                (dx * dx + dz * dz).sqrt() >= basins.spacing
            });
            if far_enough && field.heights.get(i, j) <= basins.max_height && field.slope(i, j) <= basins.max_slope {
                chosen = Some([x, z]);
                break;
            }
        }
        let Some([cx, cz]) = chosen else { continue };
        centres.push([cx, cz]);
        if let Some(lobes) = &basins.lobes {
            let lobe_seed = derive(derive(seed, salt("basin lobes")), centres.len() as u64);
            carve_lobed(field, lobes, [cx, cz], radius, depth, &rim, lobe_seed);
            continue;
        }
        let floor = field.height_at(cx, cz) - depth;
        let reach = radius * 1.4;
        let (i0, j0) = frame.nearest(cx - reach, cz - reach);
        let (i1, j1) = frame.nearest(cx + reach, cz + reach);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let [x, z] = frame.position(i, j);
                let wobble = 1.0 + 0.45 * rim.sample(x / (radius * 0.7), z / (radius * 0.7));
                let (dx, dz) = (x - cx, z - cz);
                let d = (dx * dx + dz * dz).sqrt() / (radius * wobble);
                if d >= 1.0 {
                    continue;
                }
                let profile = (1.0 - d * d) * (1.0 - d * d);
                let h = field.heights.get(i, j);
                field.heights.set(i, j, min(h, lerp(h, floor, profile)));
            }
        }
    }
}

/// A basin at `centre` `radius` metres across and `depth` deep carved as its own hollow and its
/// `lobes` (see [`Lobes`]), run together, every shore pushed about by `warp`; it only lowers the
/// ground.
fn carve_lobed(
    field: &mut Heightfield,
    lobes: &Lobes,
    [cx, cz]: [f32; 2],
    radius: f32,
    depth: f32,
    warp: &Fractal,
    seed: u64,
) {
    let mut rng = Random::seeded(seed);
    let extra = lobes.count[0] + rng.below(lobes.count[1] - lobes.count[0] + 1);
    let middle = field.height_at(cx, cz);
    // Each hollow's middle, radius and floor: none sits higher than the basin's own middle.
    let mut hollows = vec![[cx, cz, radius, middle - depth]];
    for _ in 0..extra {
        // A direction drawn in the square and kept to the ring round the disc's middle (no trig).
        let mut dir = [1.0f32, 0.0];
        for _ in 0..8 {
            let (ux, uz) = (rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
            let d2 = ux * ux + uz * uz;
            if d2 > 0.04 && d2 <= 1.0 {
                let d = d2.sqrt();
                dir = [ux / d, uz / d];
                break;
            }
        }
        let out = lobes.spread * radius * rng.range(0.5, 1.0);
        let (x, z) = (cx + dir[0] * out, cz + dir[1] * out);
        let r = radius * rng.range(0.45, 0.8);
        let d = depth * rng.range(0.5, 0.9);
        hollows.push([x, z, r, min(field.height_at(x, z), middle) - d]);
    }
    let frame = field.frame;
    let push = lobes.warp * radius;
    let reach = (lobes.spread + 1.0) * radius + push;
    let (i0, j0) = frame.nearest(cx - reach, cz - reach);
    let (i1, j1) = frame.nearest(cx + reach, cz + reach);
    let scale = radius * 0.8;
    for j in j0..=j1 {
        for i in i0..=i1 {
            let [x, z] = frame.position(i, j);
            let (u, v) = (x / scale, z / scale);
            let (wx, wz) = (x + push * warp.sample(u, v), z + push * warp.sample(u + 31.7, v - 17.3));
            let h = field.heights.get(i, j);
            let mut lowest = h;
            for &[hx, hz, r, floor] in &hollows {
                let (dx, dz) = (wx - hx, wz - hz);
                let d2 = (dx * dx + dz * dz) / (r * r);
                if d2 < 1.0 {
                    let profile = (1.0 - d2) * (1.0 - d2);
                    lowest = min(lowest, lerp(h, floor, profile));
                }
            }
            field.heights.set(i, j, lowest);
        }
    }
}
