//! Triangle meshes of the land and its water, for drawing. Plain CPU data (positions, normals,
//! linear RGB colours, occlusion, surface parameters, `u32` indices); whatever renders them
//! uploads them as they are.
//!
//! This is presentation: colours may use any math (sRGB through `integra_math::color`), and
//! nothing here feeds the simulation. The geometry, though, is the heightfield's own: two triangles per cell along the
//! same diagonal [`Heightfield::height_at`](crate::Heightfield::height_at) uses.

use integra_kernel::math::Vec3;
use integra_math::color::{MISSING, hex_linear};
use integra_math::ease::smoothstep;
use integra_math::vec::UP;

use crate::ecology::{Field, Site, TREE_REACH};
use crate::grid::{Frame, Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp01, derive, max, min, salt};
use crate::recipe::Ecology;
use crate::{Land, Prop, Props};

#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Linear RGB.
    pub color: [f32; 3],
    /// Light from the sky reaching this point, 0..1: the land's own horizon, crowns above.
    pub occlusion: f32,
    /// How far it sways in the wind (0: the land never does).
    pub sway: f32,
    /// Ground: material weights as [`ground_params`] packs them. Water: `[depth below the surface, 1 over
    /// its shore (a point not the lake's own) else 0, 0]`.
    pub params: [f32; 3],
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Bounds of the vertices: `(min, max)`.
    pub bounds: ([f32; 3], [f32; 3]),
}

impl Mesh {
    fn finish(mut self) -> Mesh {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for v in &self.vertices {
            for a in 0..3 {
                lo[a] = lo[a].min(v.position[a]);
                hi[a] = hi[a].max(v.position[a]);
            }
        }
        self.bounds = (lo, hi);
        self
    }
}

/// The colour of every sample: its zone's colours mixed in patches, brightness varied a little,
/// softened across zone borders.
pub fn colors(land: &Land) -> Grid<[f32; 3]> {
    let frame = land.ground.frame;
    let zones = &land.recipe.zones;
    let pair = |colors: &[String]| {
        let a = hex_linear(&colors[0]).unwrap_or(MISSING);
        (a, colors.get(1).map_or(a, |c| hex_linear(c).unwrap_or(MISSING)))
    };
    let palette: Vec<([f32; 3], [f32; 3])> = zones.rules.iter().map(|z| pair(&z.colors)).collect();
    // Where the ramp reaches 1, each zone is drawn in its far colours (its own without them).
    let far: Vec<([f32; 3], [f32; 3])> =
        zones.rules.iter().map(|z| pair(z.far.as_deref().unwrap_or(&z.colors))).collect();
    let patches = Fractal::fbm(derive(land.seed, salt("color patches")) as u32, 3);
    let grain = Fractal::fbm(derive(land.seed, salt("color grain")) as u32, 2);
    let nx = frame.nx;
    let mut out = Grid::new(nx, frame.nz, [0.0f32; 3]);
    // A row at a time, both noises sampled for the whole row at once (the same values as one by
    // one, see `Fractal::sample_many`).
    let (mut xs, mut zs) = (vec![0.0f32; nx], vec![0.0f32; nx]);
    let (mut patch, mut grains) = (vec![0.0f32; nx], vec![0.0f32; nx]);
    for j in 0..frame.nz {
        for i in 0..nx {
            let [x, z] = frame.position(i, j);
            (xs[i], zs[i]) = (x / zones.patches, z / zones.patches);
        }
        patches.sample_many(&mut xs, &mut zs, &mut patch);
        for i in 0..nx {
            let [x, z] = frame.position(i, j);
            (xs[i], zs[i]) = (x * 0.7, z * 0.7);
        }
        grain.sample_many(&mut xs, &mut zs, &mut grains);
        let row = &mut out.data[j * nx..(j + 1) * nx];
        for (i, color) in row.iter_mut().enumerate() {
            let zone = land.zones.get(i, j) as usize;
            let (mut a, mut b) = palette[zone];
            if let Some(ramp) = &land.ramp {
                let r = ramp.get(i, j);
                let (fa, fb) = far[zone];
                a = [0, 1, 2].map(|c| a[c] + (fa[c] - a[c]) * r);
                b = [0, 1, 2].map(|c| b[c] + (fb[c] - b[c]) * r);
            }
            let t = smoothstep(-0.35, 0.35, patch[i]);
            let shade = 1.0 + 0.07 * grains[i];
            *color = [0, 1, 2].map(|c| (a[c] + (b[c] - a[c]) * t) * shade);
        }
    }
    soften(&out)
}

/// A ground vertex's `params` from its material weights `[rock, soil, grass, paving]`, as the
/// renderer's ground shading reads them: `[rock - paving, soil, grass]`. Rock and paving share
/// the first (rock positive, paving negative): no zone is made of both (the recipe refuses it),
/// so they only meet where one zone's ground softens into another's.
pub fn ground_params(m: [f32; 4]) -> [f32; 3] {
    [m[0] - m[3], m[1], m[2]]
}

/// One 3×3 pass that softens one-sample steps (between zones): the weighted mean of a sample
/// (weight 2) and its neighbours on the map (weight 1 each).
fn soften<const N: usize>(grid: &Grid<[f32; N]>) -> Grid<[f32; N]> {
    let (nx, nz) = (grid.nx, grid.nz);
    let mut soft = grid.clone();
    let edge = |i: usize, j: usize| {
        let mut sum = [0.0f32; N];
        let mut count = 0.0;
        for b in j.saturating_sub(1)..=(j + 1).min(nz - 1) {
            for a in i.saturating_sub(1)..=(i + 1).min(nx - 1) {
                let c = grid.get(a, b);
                let w = if (a, b) == (i, j) { 2.0 } else { 1.0 };
                for k in 0..N {
                    sum[k] += c[k] * w;
                }
                count += w;
            }
        }
        sum.map(|s| s / count)
    };
    for j in 0..nz {
        if j == 0 || j + 1 == nz || nx < 3 {
            for i in 0..nx {
                soft.set(i, j, edge(i, j));
            }
            continue;
        }
        soft.set(0, j, edge(0, j));
        soft.set(nx - 1, j, edge(nx - 1, j));
        // Inside, all nine are there: the same sum in the same order (weights 1 and 2 are exact),
        // over a count of 10, without the per-sample bounds.
        let row = |j: usize| grid.data[j * nx..(j + 1) * nx].as_flattened();
        let out = soft.data[j * nx + 1..(j + 1) * nx - 1].as_flattened_mut();
        mean(out, [row(j - 1), row(j), row(j + 1)], N);
    }
    soft
}

/// The means of [`soften`] of a row's inner samples, `parts` numbers each, from the rows above it, its own and below.
#[inline(never)]
fn mean(out: &mut [f32], rows: [&[f32]; 3], parts: usize) {
    let n = out.len();
    let [a, b, c] = rows.map(|row| [&row[..n], &row[parts..][..n], &row[2 * parts..][..n]]);
    for i in 0..n {
        let sum = 0.0 + a[0][i] + a[1][i] + a[2][i] + b[0][i] + b[1][i] * 2.0 + b[2][i] + c[0][i] + c[1][i] + c[2][i];
        out[i] = sum / 10.0;
    }
}

/// How the ground looks, sample by sample: colour, material weights (`[rock, soil, grass, paving]`) and
/// sky occlusion. Plain data, carried bit for bit by any serde format (worked out off a page's
/// thread and handed over).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Appearance {
    pub colors: Grid<[f32; 3]>,
    pub materials: Grid<[f32; 4]>,
    pub occlusion: Grid<f32>,
}

/// The ground's appearance: zone colours and materials softened across borders, paler on ridges
/// and darker in gullies (see [`convexity`]); occlusion from the land's own horizon; under the crowns of `props` (layers with a canopy) shade, and leaf
/// litter instead of turf; damp, darker ground just above the waterline; bare earth showing on
/// steep grassy slopes; then the recipe's pigments painted over it.
pub fn appearance(land: &Land, props: Option<&Props>) -> Appearance {
    let frame = land.ground.frame;
    let (nx, nz) = (frame.nx, frame.nz);
    let mut colors = colors(land);
    let zone_materials: Vec<[f32; 4]> = land.recipe.zones.rules.iter().map(|z| z.material.weights()).collect();
    let mut materials = Grid::new(nx, nz, [0.0f32; 4]);
    for (k, &zone) in land.zones.data.iter().enumerate() {
        materials.data[k] = zone_materials[zone as usize];
    }
    let mut materials = soften(&materials);
    let mut occlusion = horizon_occlusion(land);

    // Relief that reads from afar: ridges and spurs paler (weathered, dry), gullies and hollows
    // darker (damp, debris, shade), most where the ground is bare.
    let convexity = convexity(land);
    for k in 0..colors.len() {
        let m = materials.data[k];
        let bare = min(m[0] + m[3] + 0.5 * m[1], 1.0);
        let t = (convexity.data[k] / 2.0).clamp(-1.0, 1.0);
        let gain = 1.0 + t * (0.1 + 0.2 * bare);
        colors.data[k] = colors.data[k].map(|c| c * gain);
    }

    // Damp ground at the waterline; earth through turf on steep slopes.
    for k in 0..materials.len() {
        let shore = land.hydrology.shore.data[k];
        if land.hydrology.lake.data[k] == 0 && shore < 1.6 {
            let wet = 1.0 - smoothstep(0.2, 1.6, shore);
            colors.data[k] = colors.data[k].map(|c| c * (1.0 - 0.35 * wet));
        }
        let slope = land.slope.data[k];
        let m = &mut materials.data[k];
        let bare = smoothstep(0.5, 0.95, slope) * 0.6 * m[2];
        m[2] -= bare;
        m[1] += bare;
    }

    // Under the crowns.
    if let Some(props) = props {
        let mut shade = Grid::new(nx, nz, 0.0f32);
        for prop in &props.items {
            let layer = &props.layers[prop.layer as usize];
            if layer.canopy <= 0.0 {
                continue;
            }
            let r = layer.canopy * prop.scale;
            let reach = r * 1.35;
            let (i0, j0) = frame.nearest(prop.x - reach, prop.z - reach);
            let (i1, j1) = frame.nearest(prop.x + reach, prop.z + reach);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let [x, z] = frame.position(i, j);
                    let d = ((x - prop.x) * (x - prop.x) + (z - prop.z) * (z - prop.z)).sqrt();
                    let s = 1.0 - smoothstep(r * 0.35, reach, d);
                    let k = shade.index(i, j);
                    shade.data[k] = 1.0 - (1.0 - shade.data[k]) * (1.0 - s * 0.7);
                }
            }
        }
        for k in 0..shade.len() {
            let s = shade.data[k];
            if s <= 0.0 {
                continue;
            }
            occlusion.data[k] *= 1.0 - 0.3 * s;
            let litter = materials.data[k][2] * 0.75 * s;
            materials.data[k][2] -= litter;
            materials.data[k][1] += litter;
            // Needles and old leaves: browner, darker.
            let c = &mut colors.data[k];
            *c = [c[0] * (1.0 - 0.18 * s), c[1] * (1.0 - 0.3 * s), c[2] * (1.0 - 0.4 * s)];
        }
    }
    if !land.recipe.pigments.is_empty() {
        paint(land, props, &mut colors, &materials);
    }
    Appearance { colors, materials, occlusion }
}

/// The recipe's pigments, in order, painted over the ground's colours (see
/// [`crate::recipe::Pigment`]): each sample's hue drawn towards the pigment's where its zone,
/// site, material and patches agree.
fn paint(land: &Land, props: Option<&Props>, colors: &mut Grid<[f32; 3]>, materials: &Grid<[f32; 4]>) {
    let frame = land.ground.frame;
    let luma = |c: [f32; 3]| (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(1e-5);
    // The trees are gone through only for a pigment that asks after them.
    let asks = |e: &Ecology| e.trees.is_some() || e.canopy.is_some();
    let field = land.recipe.pigments.iter().any(|p| asks(&p.ecology)).then(|| Field::new(land, props));
    // A row's samples where a pigment goes on, how much of it but for its patches, and where those are looked up.
    let mut on_row: Vec<(usize, f32)> = Vec::with_capacity(frame.nx);
    let (mut us, mut vs) = (Vec::with_capacity(frame.nx), Vec::with_capacity(frame.nx));
    let mut patches = vec![0.0f32; frame.nx];
    for (index, pigment) in land.recipe.pigments.iter().enumerate() {
        let tone = hex_linear(&pigment.color).unwrap_or(MISSING);
        let zones: Vec<f32> = land
            .recipe
            .zones
            .rules
            .iter()
            .map(|z| if pigment.zones.is_empty() { 1.0 } else { pigment.zones.get(&z.name).copied().unwrap_or(0.0) })
            .collect();
        let noise = Fractal::fbm(derive(land.seed, salt(&format!("pigment {index} {}", pigment.name))) as u32, 4);
        let (sin, cos) = pigment.patches.as_ref().map_or(0.0, |p| p.angle.to_radians()).sin_cos();
        let anywhere = pigment.ecology == Ecology::default();
        for j in 0..frame.nz {
            on_row.clear();
            us.clear();
            vs.clear();
            for i in 0..frame.nx {
                let k = colors.index(i, j);
                let zone = zones[land.zones.data[k] as usize];
                if zone <= 0.0 {
                    continue;
                }
                let m = materials.data[k];
                let on = pigment.materials.map_or(1.0, |w| clamp01(m[0] * w[0] + m[1] * w[1] + m[2] * w[2]));
                if on <= 0.0 {
                    continue;
                }
                let suit = if anywhere {
                    1.0
                } else {
                    pigment.ecology.suit(&unlit_site(land, field.as_ref().filter(|_| asks(&pigment.ecology)), i, j))
                };
                if suit <= 0.0 {
                    continue;
                }
                on_row.push((k, pigment.amount * zone * on * suit));
                if let Some(p) = &pigment.patches {
                    let [x, z] = frame.position(i, j);
                    // Along the streaks' length the noise is stretched out.
                    let (u, v) = (x * cos + z * sin, -x * sin + z * cos);
                    us.push(u / (p.scale * p.stretch));
                    vs.push(v / p.scale);
                }
            }
            // The noise of the whole row at once ([`Fractal::sample_many`]).
            let patches = &mut patches[..on_row.len()];
            match &pigment.patches {
                Some(p) => {
                    noise.sample_many(&mut us, &mut vs, patches);
                    patches.iter_mut().for_each(|n| *n = smoothstep(p.cover[0], p.cover[1], *n));
                }
                None => patches.fill(1.0),
            }
            for (&(k, much), &patch) in on_row.iter().zip(&*patches) {
                let t = much * patch * land.ramp_weight(pigment.ramp, k);
                if t <= 0.0 {
                    continue;
                }
                let c = colors.data[k];
                let keep = luma(c) / luma(tone);
                let k_value = keep + (1.0 - keep) * pigment.value;
                colors.data[k] = [0, 1, 2].map(|a| c[a] + (tone[a] * k_value - c[a]) * t);
            }
        }
    }
}

/// What `land` offers at a sample of its own grid, for what is painted before a sun is known: open and flat to it
/// (0.5), and with the trees of `field` where that is given.
fn unlit_site(land: &Land, field: Option<&Field>, i: usize, j: usize) -> Site {
    let [x, z] = land.ground.frame.position(i, j);
    let k = land.moisture.index(i, j);
    Site {
        moisture: land.moisture.data[k],
        slope: land.slope.data[k],
        sun: 0.5,
        shore: land.hydrology.shore.data[k],
        trees: field.map_or(TREE_REACH, |f| f.trees(x, z)),
        canopy: field.map_or(0.0, |f| f.canopy(x, z)),
        height: land.ground.heights.data[k],
        normal: UP,
    }
}

/// The eight ways to a sample's neighbours, all round.
const WAYS: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// How far each sample stands above (positive: ridges, spurs, knolls) or below (gullies,
/// hollows) the land around it, metres: its height less the mean of rings 2 m and 6 m out.
pub fn convexity(land: &Land) -> Grid<f32> {
    let frame = land.ground.frame;
    let heights = &land.ground.heights;
    let (nx, nz) = (frame.nx, frame.nz);
    let mut out = Grid::new(nx, nz, 0.0f32);
    for (distance, weight) in [(2.0f32, 0.6f32), (6.0, 0.4)] {
        let r = ((distance / frame.cell).round() as usize).max(1);
        // Off the map, the nearest sample on it: every row with its ends drawn out by the ring's reach.
        let wide = nx + 2 * r;
        let mut rows = Vec::with_capacity(wide * nz);
        for row in heights.data.chunks_exact(nx) {
            rows.extend(std::iter::repeat_n(row[0], r));
            rows.extend_from_slice(row);
            rows.extend(std::iter::repeat_n(row[nx - 1], r));
        }
        for j in 0..nz {
            let around = WAYS.map(|(dx, dz)| {
                let there = (j as i32 + dz * r as i32).clamp(0, nz as i32 - 1) as usize * wide;
                &rows[there + (r as i32 + dx * r as i32) as usize..][..nx]
            });
            ring(&mut out.data[j * nx..(j + 1) * nx], &heights.data[j * nx..(j + 1) * nx], around, weight);
        }
    }
    out
}

/// Add to each of `out` how far the ground `here` stands above the mean of the eight `around` it, times `weight`.
#[inline(never)]
fn ring(out: &mut [f32], here: &[f32], around: [&[f32]; 8], weight: f32) {
    let n = out.len();
    let here = &here[..n];
    let [a, b, c, d, e, f, g, h] = around.map(|row| &row[..n]);
    for i in 0..n {
        let sum = 0.0 + a[i] + b[i] + c[i] + d[i] + e[i] + f[i] + g[i] + h[i];
        out[i] += (here[i] - sum / 8.0) * weight;
    }
}

/// How much of the sky each sample sees past the land around it: in eight directions, the
/// highest the land rises out to ~30 m, as the share of cosine-weighted sky light left (a
/// horizon at θ all round leaves cos²θ).
pub fn horizon_occlusion(land: &Land) -> Grid<f32> {
    let frame = land.ground.frame;
    let heights = &land.ground.heights.data;
    let (nx, nz) = (frame.nx, frame.nz);
    let cell = frame.cell;
    let steps: Vec<i32> =
        [1.5f32, 3.0, 5.0, 8.0, 13.0, 20.0, 30.0].iter().map(|d| ((d / cell).round() as i32).max(1)).collect();
    let mut out = Grid::new(nx, nz, 1.0f32);
    // A row at a time, a direction at a time, a step at a time: the same samples, divisions and
    // maxima per sample in the same order as marching out from each sample in turn (a march stops
    // at the border, and every later step of it would be off the map too), but as straight runs
    // along rows.
    let mut best = vec![0.0f32; nx];
    let mut blocked = vec![0.0f32; nx];
    for j in 0..nz {
        let here = &heights[j * nx..(j + 1) * nx];
        blocked.fill(0.0);
        for (dx, dz) in WAYS {
            let len = ((dx * dx + dz * dz) as f32).sqrt();
            best.fill(0.0);
            for &n in &steps {
                let b = j as i32 + dz * n;
                if b < 0 || b >= nz as i32 {
                    break;
                }
                let shift = dx * n;
                // Samples i whose neighbour i + shift is on the map.
                let (lo, hi) = ((-shift).max(0) as usize, (nx as i32 - shift.max(0)).max(0) as usize);
                if lo >= hi {
                    break;
                }
                let start = b as usize * nx;
                let there =
                    &heights[(start as i32 + lo as i32 + shift) as usize..(start as i32 + hi as i32 + shift) as usize];
                let run = n as f32 * len * cell;
                for ((best, &h), &t) in best[lo..hi].iter_mut().zip(&here[lo..hi]).zip(there) {
                    let rise = t - h;
                    // Not `f32::max`: WebAssembly has no instruction for that one.
                    *best = max(*best, rise / run);
                }
            }
            // sin²θ from tanθ.
            for (blocked, &best) in blocked.iter_mut().zip(&best) {
                *blocked += best * best / (1.0 + best * best);
            }
        }
        for (o, &blocked) in out.data[j * nx..(j + 1) * nx].iter_mut().zip(&blocked) {
            *o = 1.0 - blocked / WAYS.len() as f32;
        }
    }
    out
}

/// The ground, in square chunks of `chunk` cells (the last ones may be smaller), its appearance
/// shaped by `props` (see [`appearance`]): [`geometry`] with colour, occlusion and material
/// weights baked into every vertex.
pub fn ground(land: &Land, props: Option<&Props>, chunk: usize) -> Vec<Mesh> {
    let look = GroundLook::new(land, props, chunk);
    (0..look.chunk_count()).map(|index| look.chunk(land, index, |_, _| false)).collect()
}

/// The ground as drawn, kept so its chunks can be built one at a time and built again with holes
/// (where something else draws the ground: dug matter), and so what is drawn over it can match
/// it ([`GroundLook::at`]). Plain data, as [`Appearance`] is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GroundLook {
    pub appearance: Appearance,
    /// The heightfield's normal at every sample (as [`Heightfield::normal`]).
    pub normals: Grid<[f32; 3]>,
    pub frame: Frame,
    /// Cells along a chunk's edge.
    pub chunk: usize,
}

/// The ground as drawn at a point ([`GroundLook::at`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundSample {
    pub color: [f32; 3],
    /// `[rock, soil, grass, paving]`.
    pub materials: [f32; 4],
    pub occlusion: f32,
    pub normal: [f32; 3],
}

impl GroundLook {
    pub fn new(land: &Land, props: Option<&Props>, chunk: usize) -> GroundLook {
        GroundLook {
            appearance: appearance(land, props),
            normals: normals(&land.ground),
            frame: land.ground.frame,
            chunk: chunk.max(1),
        }
    }

    /// How many chunks there are ([`ground`]'s order: row by row).
    pub fn chunk_count(&self) -> usize {
        let (x, z) = self.chunks_across();
        x * z
    }

    fn chunks_across(&self) -> (usize, usize) {
        let (cells_x, cells_z) = (self.frame.nx - 1, self.frame.nz - 1);
        (cells_x.div_ceil(self.chunk), cells_z.div_ceil(self.chunk))
    }

    /// The chunks whose cells meet the world rectangle `[x0, x1] × [z0, z1]`.
    pub fn chunks_over(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> Vec<usize> {
        let (across, deep) = self.chunks_across();
        let size = self.chunk as f32 * self.frame.cell;
        let range = |a: f32, b: f32, origin: f32, n: usize| {
            let lo = ((a - origin) / size).floor().max(0.0) as usize;
            let hi = (((b - origin) / size).floor().max(0.0) as usize).min(n - 1);
            lo..=hi
        };
        let (gx, gz) = (range(x0, x1, self.frame.origin[0], across), range(z0, z1, self.frame.origin[1], deep));
        let mut out = Vec::new();
        for cz in gz {
            for cx in gx.clone() {
                if cx < across {
                    out.push(cz * across + cx);
                }
            }
        }
        out
    }

    /// Chunk `index`, leaving out every cell whose middle `hole(x, z)` says is drawn by something
    /// else (its vertices stay, unused).
    pub fn chunk(&self, land: &Land, index: usize, hole: impl Fn(f32, f32) -> bool) -> Mesh {
        let (across, _) = self.chunks_across();
        let (cells_x, cells_z) = (self.frame.nx - 1, self.frame.nz - 1);
        let (cx, cz) = ((index % across) * self.chunk, (index / across) * self.chunk);
        let (wx, wz) = (self.chunk.min(cells_x - cx), self.chunk.min(cells_z - cz));
        let frame = self.frame;
        let look = &self.appearance;
        let mut mesh = Mesh {
            vertices: Vec::with_capacity((wx + 1) * (wz + 1)),
            indices: Vec::with_capacity(wx * wz * 6),
            ..Mesh::default()
        };
        for j in cz..=cz + wz {
            for i in cx..=cx + wx {
                let [x, z] = frame.position(i, j);
                mesh.vertices.push(Vertex {
                    position: [x, land.ground.heights.get(i, j), z],
                    normal: self.normals.get(i, j),
                    color: look.colors.get(i, j),
                    occlusion: look.occlusion.get(i, j),
                    sway: 0.0,
                    params: ground_params(look.materials.get(i, j)),
                });
            }
        }
        let row = (wx + 1) as u32;
        for j in 0..wz as u32 {
            for i in 0..wx as u32 {
                let [x, z] = frame.position(cx + i as usize, cz + j as usize);
                if hole(x + frame.cell * 0.5, z + frame.cell * 0.5) {
                    continue;
                }
                let v00 = j * row + i;
                let (v10, v01, v11) = (v00 + 1, v00 + row, v00 + row + 1);
                // Split along v00–v11, counter-clockwise seen from above.
                mesh.indices.extend_from_slice(&[v00, v11, v10, v00, v01, v11]);
            }
        }
        mesh.finish()
    }

    /// The ground as drawn at world `(x, z)`: its samples mixed bilinearly (clamped to the map).
    pub fn at(&self, x: f32, z: f32) -> GroundSample {
        let (i, j, fx, fz) = self.frame.cell_at(x, z);
        let w = [
            (i, j, (1.0 - fx) * (1.0 - fz)),
            (i + 1, j, fx * (1.0 - fz)),
            (i, j + 1, (1.0 - fx) * fz),
            (i + 1, j + 1, fx * fz),
        ];
        let mut out = GroundSample { color: [0.0; 3], materials: [0.0; 4], occlusion: 0.0, normal: [0.0; 3] };
        for (a, b, k) in w {
            let (c, m, n) =
                (self.appearance.colors.get(a, b), self.appearance.materials.get(a, b), self.normals.get(a, b));
            for e in 0..3 {
                out.color[e] += c[e] * k;
                out.normal[e] += n[e] * k;
            }
            for e in 0..4 {
                out.materials[e] += m[e] * k;
            }
            out.occlusion += self.appearance.occlusion.get(a, b) * k;
        }
        out.normal = Vec3::from_array(out.normal).normalize_or_zero().into_array();
        out
    }
}

/// The ground's geometry alone, in square chunks of `chunk` cells (the last ones may be
/// smaller): positions, normals (central differences, as [`Heightfield::normal`]), two triangles
/// per cell along the diagonal [`Heightfield::height_at`] uses, and bounds. Colour, occlusion,
/// sway and parameters are left zero; [`ground`] fills them in.
pub fn geometry(ground: &Heightfield, chunk: usize) -> Vec<Mesh> {
    let frame = ground.frame;
    let normals = normals(ground);
    let mut meshes = Vec::new();
    for (cx, cz, wx, wz) in chunks(frame, chunk) {
        let mut mesh = Mesh {
            vertices: Vec::with_capacity((wx + 1) * (wz + 1)),
            indices: Vec::with_capacity(wx * wz * 6),
            ..Mesh::default()
        };
        for j in cz..=cz + wz {
            for i in cx..=cx + wx {
                let [x, z] = frame.position(i, j);
                mesh.vertices.push(Vertex {
                    position: [x, ground.heights.get(i, j), z],
                    normal: normals.get(i, j),
                    ..Vertex::default()
                });
            }
        }
        let row = (wx + 1) as u32;
        for j in 0..wz as u32 {
            for i in 0..wx as u32 {
                let v00 = j * row + i;
                let (v10, v01, v11) = (v00 + 1, v00 + row, v00 + row + 1);
                // Split along v00–v11, counter-clockwise seen from above.
                mesh.indices.extend_from_slice(&[v00, v11, v10, v00, v01, v11]);
            }
        }
        meshes.push(mesh.finish());
    }
    meshes
}

/// The chunks of a frame, row by row: `(first cell x, first cell z, cells across, cells deep)`.
fn chunks(frame: Frame, chunk: usize) -> impl Iterator<Item = (usize, usize, usize, usize)> {
    let chunk = chunk.max(1);
    let (cells_x, cells_z) = (frame.nx - 1, frame.nz - 1);
    (0..cells_z).step_by(chunk).flat_map(move |cz| {
        (0..cells_x).step_by(chunk).map(move |cx| (cx, cz, chunk.min(cells_x - cx), chunk.min(cells_z - cz)))
    })
}

/// `Heightfield::normal` at every sample, the same to the bit: inside the map as runs along rows
/// (central differences over two cells), its border sample by sample.
fn normals(ground: &Heightfield) -> Grid<[f32; 3]> {
    let (nx, nz) = (ground.frame.nx, ground.frame.nz);
    let h = &ground.heights.data;
    let mut out = Grid::new(nx, nz, [0.0f32; 3]);
    let edge = |i: usize, j: usize| ground.normal(i, j).into_array();
    for j in 0..nz {
        if j == 0 || j + 1 == nz || nx < 3 {
            for i in 0..nx {
                out.data[j * nx + i] = edge(i, j);
            }
            continue;
        }
        out.data[j * nx] = edge(0, j);
        out.data[j * nx + nx - 1] = edge(nx - 1, j);
        // (i + 1) - (i - 1) and (j + 1) - (j - 1) cells apart, as `Heightfield::gradient` has it.
        let run = 2.0 * ground.frame.cell;
        let (above, row, below) = (&h[(j - 1) * nx..j * nx], &h[j * nx..(j + 1) * nx], &h[(j + 1) * nx..(j + 2) * nx]);
        for (k, n) in out.data[j * nx + 1..(j + 1) * nx - 1].iter_mut().enumerate() {
            let dx = (row[k + 2] - row[k]) / run;
            let dz = (below[k + 1] - above[k + 1]) / run;
            *n = Vec3::new(-dx, 1.0, -dz).normalize_or_zero().into_array();
        }
    }
    out
}

/// A vertex of a lake's surface at `position` (its level), over water `depth` metres deep: the
/// biome's shallow colour turning to its deep one as the bed falls away (`colors`, linear RGB).
/// `wet`: whether the point is the lake's own (else one of the ring round it, over its shore).
/// Every lake is drawn from these: the map's own ([`water`]) and any poured into a hole later.
pub fn water_vertex(position: [f32; 3], depth: f32, wet: bool, colors: &[[f32; 3]; 2]) -> Vertex {
    let [shallow, deep] = colors;
    let t = clamp01(depth / 7.0);
    let t = t * (2.0 - t);
    let color = [0, 1, 2].map(|c| shallow[c] + (deep[c] - shallow[c]) * t);
    Vertex {
        position,
        normal: [0.0, 1.0, 0.0],
        color,
        occlusion: 1.0,
        sway: 0.0,
        params: [depth, if wet { 0.0 } else { 1.0 }, 0.0],
    }
}

/// A lake's surface over the cells of a square grid (`cell` metres, cell `(i, k)`'s middle at
/// `((i + 0.5)·cell, (k + 0.5)·cell)`) at `level`: a quad over every square of four cell middles
/// one of which is `wet`, its corners `depth` deep (as [`water`] draws the map's lakes over its
/// samples, so the shore's ground rises through its edge; negative above the waterline).
pub fn lake_surface(
    wet: &[[i32; 2]],
    is_wet: impl Fn([i32; 2]) -> bool,
    cell: f32,
    level: f32,
    depth: impl Fn([i32; 2]) -> f32,
    colors: &[[f32; 3]; 2],
) -> Mesh {
    let mut mesh = Mesh::default();
    let mut vertex_of: std::collections::BTreeMap<[i32; 2], u32> = std::collections::BTreeMap::new();
    let mut squares: std::collections::BTreeSet<[i32; 2]> = std::collections::BTreeSet::new();
    for c in wet {
        for d in [[0, 0], [-1, 0], [0, -1], [-1, -1]] {
            squares.insert([c[0] + d[0], c[1] + d[1]]);
        }
    }
    for s in squares {
        let corners = [s, [s[0] + 1, s[1]], [s[0], s[1] + 1], [s[0] + 1, s[1] + 1]];
        if !corners.iter().any(|&c| is_wet(c)) {
            continue;
        }
        let v = corners.map(|c| {
            *vertex_of.entry(c).or_insert_with(|| {
                let (x, z) = ((c[0] as f32 + 0.5) * cell, (c[1] as f32 + 0.5) * cell);
                mesh.vertices.push(water_vertex([x, level, z], depth(c), is_wet(c), colors));
                (mesh.vertices.len() - 1) as u32
            })
        });
        let [v00, v10, v01, v11] = v;
        mesh.indices.extend_from_slice(&[v00, v11, v10, v00, v01, v11]);
    }
    mesh.finish()
}

/// One flat mesh per lake at its level, covering every cell that touches its water (the ground
/// hides the parts above the waterline). Coloured by depth, shallow to deep; each vertex's
/// `params[0]` is the depth of water over the ground there (negative above the waterline), its
/// `params[1]` 1 where the sample is not the lake's own (the ring over its shore), else 0.
pub fn water(land: &Land) -> Vec<Mesh> {
    let frame = land.ground.frame;
    let colors = land.recipe.water.colors.each_ref().map(|c| hex_linear(c).unwrap_or(MISSING));
    let lake = &land.hydrology.lake;
    let mut meshes: Vec<Mesh> = vec![Mesh::default(); land.hydrology.lakes.len()];
    // Vertex of (lake, sample), created on first use.
    let mut vertex_of: Vec<std::collections::BTreeMap<usize, u32>> =
        vec![std::collections::BTreeMap::new(); land.hydrology.lakes.len()];
    for j in 0..frame.nz - 1 {
        for i in 0..frame.nx - 1 {
            let corners = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)];
            let mut ids: Vec<u16> = corners.iter().map(|&(a, b)| lake.get(a, b)).filter(|&l| l != 0).collect();
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                let index = id as usize - 1;
                let level = land.hydrology.lakes[index].level;
                let mesh = &mut meshes[index];
                let map = &mut vertex_of[index];
                let mut v = [0u32; 4];
                for (k, &(a, b)) in corners.iter().enumerate() {
                    let sample = lake.index(a, b);
                    v[k] = *map.entry(sample).or_insert_with(|| {
                        let [x, z] = frame.position(a, b);
                        let depth = level - land.ground.heights.data[sample];
                        mesh.vertices.push(water_vertex([x, level, z], depth, lake.get(a, b) == id, &colors));
                        (mesh.vertices.len() - 1) as u32
                    });
                }
                let [v00, v10, v01, v11] = v;
                mesh.indices.extend_from_slice(&[v00, v11, v10, v00, v01, v11]);
            }
        }
    }
    meshes.into_iter().map(Mesh::finish).collect()
}

/// Where a prop's mesh goes: mesh space (base at the origin, Y up) → world, column-major. Turned
/// by `yaw` about +Y, scaled by `scale`, then moved to the prop's base `(x, y, z)`.
pub fn prop_transform(prop: &Prop) -> [[f32; 4]; 4] {
    let (sin, cos) = prop.yaw.sin_cos();
    let s = prop.scale;
    [[cos * s, 0.0, -sin * s, 0.0], [0.0, s, 0.0, 0.0], [sin * s, 0.0, cos * s, 0.0], [prop.x, prop.y, prop.z, 1.0]]
}
