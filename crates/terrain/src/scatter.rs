//! Props scattered over the land: trees, rocks, bushes, whatever a recipe's layers name.
//!
//! Each layer lays a grid of candidate cells `spacing` wide over the map; each cell offers one
//! jittered spot, kept with probability `density · cell area · clumping` if its zone, slope and
//! distance to water allow, and if it keeps its distance from what was already placed (this
//! layer by `spacing`, earlier layers by both radii plus `clearance`). Every cell draws from its
//! own seeded stream, so reserving a clearing or retuning one layer leaves everything else where
//! it was.
//!
//! A layer may also ask to be grown where nature would put it rather than wherever its zones
//! allow, each option multiplying the cell's chance (read from [`Habitat`], built once per land
//! for what the layers ask):
//!
//! - **`fall`**: rocks come from somewhere: where blocks shed off steep ground above came to rest
//!   (talus under cliffs, the most at the foot, fewer out to the runout) and along stream beds,
//!   `stray` of the density anywhere else; `sort` grows the blocks that ran farthest the largest.
//! - **`niche`**: bands of moisture, slope, height in the land's range, height above the floor,
//!   distance to the shore, the path and the floor's edge, water drained and light (pines up the dry
//!   ridges, maples in the moist hollows, undergrowth where the crowns let light through,
//!   reeds only in the wet, palms only near water, acacias along the washes).
//! - **`groves`**: stands round parents on a jittered grid, glades between them and `open` of
//!   the density for lone trees; layers of one `group` share their stands; `taper` stands the old trees
//!   in the middle and the young at the edge.
//! - **`edge`**: thicker along the edges of earlier tall layers, kept from under their crowns.
//! - **`kin`**: beside instances of earlier layers rather than cell by cell: a stump by the trunk
//!   that fell from it, small stones about a large one.
//! - **`rests`**: laid on the lowest ground under its foot, its uphill side let into the slope, a
//!   trunk along the contour: nothing hangs in the air.
//! - **`settled`**: metres kept off whatever a settlement built (the grid `scatter_avoiding` is
//!   given): no wild rocks in the yards.
//!
//! What is `solid` never stands on the course's path. A layer that asks for none of these is placed
//! by its zones alone.

use integra_kernel::Random;
use integra_math::ease::smoothstep;
use serde::{Deserialize, Serialize};

use crate::Land;
use crate::ecology::{band, bilinear};
use crate::grid::{Frame, Grid};
use crate::habitat::Habitat;
use crate::noise::Fractal;
use crate::num::{clamp, clamp01, derive, hash2, lerp, max, min, salt, sin_cos_turns, turns, within};
use crate::recipe::{Band, Groves, Kin, Niche, Recipe, Rests, ScatterLayer};
use crate::water::FAR;

/// What a layer's instances are, for whoever uses them (rules collide, renderers draw).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropLayer {
    pub name: String,
    pub model: Option<String>,
    /// Footprint radius at scale 1, metres.
    pub radius: f32,
    /// Height at scale 1, metres.
    pub height: f32,
    pub solid: bool,
    /// Crown radius at scale 1, metres (drawing: the ground beneath is shaded); 0 for none.
    pub canopy: f32,
    /// How many seeds its model is built from (drawing).
    pub variants: u32,
    /// What the reach of its near levels of detail is multiplied by (drawing).
    pub detail: f32,
    /// Whether it casts shadows (drawing).
    pub shadows: bool,
}

/// One placed prop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prop {
    /// Index into [`Props::layers`].
    pub layer: u16,
    /// Base position, world metres (`y` is the ground minus the layer's sink).
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub scale: f32,
    /// Rotation about +Y, radians, 0..2π (drawing only).
    pub yaw: f32,
}

/// A circle no prop may overlap: a site a game reserves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearing {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
}

/// Every placed prop, and a spatial index to find them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Props {
    pub layers: Vec<PropLayer>,
    pub items: Vec<Prop>,
    index: Buckets,
    /// The largest footprint of any prop, metres (how far `near` must look).
    largest: f32,
}

impl Props {
    pub fn empty(land: &Land) -> Props {
        Props { layers: Vec::new(), items: Vec::new(), index: Buckets::new(land), largest: 0.0 }
    }

    /// Footprint radius of a prop, metres.
    pub fn radius(&self, prop: &Prop) -> f32 {
        self.layers[prop.layer as usize].radius * prop.scale
    }

    /// Height of a prop, metres.
    pub fn height(&self, prop: &Prop) -> f32 {
        self.layers[prop.layer as usize].height * prop.scale
    }

    /// Props whose footprint comes within `distance` of `(x, z)`, in placement order.
    pub fn near(&self, x: f32, z: f32, distance: f32) -> impl Iterator<Item = &Prop> {
        let reach = distance + self.largest;
        let mut found: Vec<u32> = Vec::new();
        self.index.visit(x, z, reach, |i| found.push(i));
        found.sort_unstable();
        found.into_iter().map(|i| &self.items[i as usize]).filter(move |p| {
            let (dx, dz) = (p.x - x, p.z - z);
            let r = self.radius(p) + distance;
            dx * dx + dz * dz < r * r
        })
    }

    /// Every prop whose footprint may come within `distance` of the segment from `a` to `b` (each
    /// `[x, z]`), with its index in [`Props::items`]: each once, in no particular order, until `f`
    /// says it has found what it looks for (returns true; so does this). Only the buckets the
    /// segment passes near are visited, so a long line costs what its length does, not its box.
    /// The caller makes the exact test.
    pub fn along(&self, a: [f32; 2], b: [f32; 2], distance: f32, mut f: impl FnMut(usize, &Prop) -> bool) -> bool {
        let reach = distance.max(0.0) + self.largest;
        let (c0, r0) = self.index.cell(a[0].min(b[0]) - reach, a[1].min(b[1]) - reach);
        let (c1, r1) = self.index.cell(a[0].max(b[0]) + reach, a[1].max(b[1]) + reach);
        let size = self.index.size;
        // A bucket counts when its middle lies within its half diagonal and `reach` of the segment.
        let near = reach + size * std::f32::consts::FRAC_1_SQRT_2;
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let length2 = dx * dx + dz * dz;
        for r in r0..=r1 {
            for c in c0..=c1 {
                let mx = self.index.origin[0] + (c as f32 + 0.5) * size;
                let mz = self.index.origin[1] + (r as f32 + 0.5) * size;
                let t =
                    if length2 > 0.0 { (((mx - a[0]) * dx + (mz - a[1]) * dz) / length2).clamp(0.0, 1.0) } else { 0.0 };
                let (ex, ez) = (a[0] + dx * t - mx, a[1] + dz * t - mz);
                if ex * ex + ez * ez > near * near {
                    continue;
                }
                for &item in &self.index.cells[r * self.index.cols + c] {
                    if f(item as usize, &self.items[item as usize]) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Solid props near `(x, z)` (see [`Props::near`]).
    pub fn solid_near(&self, x: f32, z: f32, distance: f32) -> impl Iterator<Item = &Prop> {
        self.near(x, z, distance).filter(|p| self.layers[p.layer as usize].solid)
    }

    /// [`Props::near`], with each prop's index in [`Props::items`]: for whoever keeps state about
    /// particular props (a game that lets players fell trees).
    pub fn near_indexed(&self, x: f32, z: f32, distance: f32) -> impl Iterator<Item = (usize, &Prop)> {
        let reach = distance + self.largest;
        let mut found: Vec<u32> = Vec::new();
        self.index.visit(x, z, reach, |i| found.push(i));
        found.sort_unstable();
        found.into_iter().map(|i| (i as usize, &self.items[i as usize])).filter(move |(_, p)| {
            let (dx, dz) = (p.x - x, p.z - z);
            let r = self.radius(p) + distance;
            dx * dx + dz * dz < r * r
        })
    }

    /// How many props of each layer, in layer order.
    pub fn counts(&self) -> Vec<usize> {
        let mut counts = vec![0; self.layers.len()];
        for p in &self.items {
            counts[p.layer as usize] += 1;
        }
        counts
    }

    /// Place props of the scatter layer named `layer` by hand, after the scatter (a thicket a game
    /// plants where its level says): each spot `[x, y, z, scale, turn]` is a prop at `(x, z)` standing
    /// on ground at height `y` (bedded in as a scattered one is), `scale` times the layer's size and
    /// turned `turn` of a full turn (0..1). Nothing is kept clear and nothing crowds them. How many
    /// were placed: none for a layer `recipe` does not scatter.
    pub fn plant(&mut self, recipe: &Recipe, layer: &str, spots: impl IntoIterator<Item = [f32; 5]>) -> usize {
        let Some(index) = self.layers.iter().position(|l| l.name == layer) else { return 0 };
        let Some(spec) = recipe.scatter.iter().find(|l| l.name == layer) else { return 0 };
        let before = self.items.len();
        for [x, ground, z, scale, turn] in spots {
            let y = ground - spec.sink * scale;
            self.push(Prop { layer: index as u16, x, y, z, scale, yaw: clamp01(turn) * std::f32::consts::TAU });
        }
        self.items.len() - before
    }

    /// Take out every prop marked in `felled` (one mark a prop, in order); the rest keep their order. How
    /// many went.
    pub fn fell(&mut self, felled: &[bool]) -> usize {
        let before = self.items.len();
        let items = std::mem::take(&mut self.items);
        self.index.cells.iter_mut().for_each(Vec::clear);
        for (prop, felled) in items.into_iter().zip(felled) {
            if !felled {
                self.push(prop);
            }
        }
        before - self.items.len()
    }

    fn push(&mut self, prop: Prop) {
        self.largest = max(self.largest, self.radius(&prop));
        self.index.insert(self.items.len() as u32, prop.x, prop.z);
        self.items.push(prop);
    }
}

/// Scatter every layer of `recipe` over `land`, keeping `keep_clear` free, and every sample
/// `blocked` marks (a grid on the land's frame: roads, buildings), if given, out of every
/// prop's footprint (and a layer's `settled` metres beyond it).
pub fn scatter(
    land: &Land,
    recipe: &Recipe,
    seed: u64,
    keep_clear: &[Clearing],
    blocked: Option<&Grid<bool>>,
) -> Props {
    let habitat = Habitat::new(land, recipe, blocked);
    let mut props = Props::empty(land);
    props.layers = recipe
        .scatter
        .iter()
        .map(|l| PropLayer {
            name: l.name.clone(),
            model: l.model.clone(),
            radius: l.radius,
            height: l.height,
            solid: l.solid,
            canopy: l.canopy,
            variants: l.variants,
            detail: l.detail,
            shadows: l.shadows,
        })
        .collect();
    let zone_blocks = ZoneBlocks::new(land);
    let ground = Ground::new(land, recipe, &habitat, keep_clear, blocked);

    for (layer_index, layer) in recipe.scatter.iter().enumerate() {
        let layer_seed = derive(seed, salt(&layer.name));
        let density: Vec<f32> =
            recipe.zones.rules.iter().map(|z| layer.density.get(&z.name).copied().unwrap_or(0.0)).collect();
        if density.iter().all(|&d| d <= 0.0) {
            continue;
        }
        let first = props.items.len();
        let sky = layer.niche.as_ref().and_then(|n| n.light).map(|_| Sky::new(&props, land));
        match &layer.kin {
            Some(kin) => ground.beside(&mut props, layer_index, kin, layer_seed, &density, sky.as_ref()),
            None => ground.over(&mut props, layer_index, seed, layer_seed, &density, sky.as_ref(), &zone_blocks),
        }
        debug_assert!(props.items[first..].iter().all(|p| p.layer as usize == layer_index));
    }
    props
}

/// How far beyond a trail's edge a solid prop's own must be, metres.
const OFF_TRAIL: f32 = 0.3;
/// The share of its footprint's radius a round thing's foot is taken to stand on.
const FOOT: f32 = 0.7;
/// How far the ground off the downhill side of a trunk that rests may lie under it, metres.
const OFF_SIDE: f32 = 0.2;

/// A place drawn for a prop: where, on which sample of the land's grid, how large and how turned
/// (in turns), and the one it was drawn beside, if any (which does not crowd it).
struct Spot {
    x: f32,
    z: f32,
    index: usize,
    scale: f32,
    turn: f32,
    host: Option<u32>,
}

/// The ground props are placed on: the land and all that keeps them off it.
struct Ground<'a> {
    land: &'a Land,
    recipe: &'a Recipe,
    habitat: &'a Habitat,
    keep_clear: &'a [Clearing],
    blocked: Option<&'a Grid<bool>>,
    /// Every sample's distance to the path's line, and half the path's width.
    trail: Option<(&'a Grid<f32>, f32)>,
}

impl<'a> Ground<'a> {
    fn new(
        land: &'a Land,
        recipe: &'a Recipe,
        habitat: &'a Habitat,
        keep_clear: &'a [Clearing],
        blocked: Option<&'a Grid<bool>>,
    ) -> Ground<'a> {
        let distance = land.course.as_ref().and_then(|c| c.path_distance.as_ref());
        let trail = distance.zip(recipe.shape.path.as_ref()).map(|(d, p)| (d, p.width * 0.5));
        Ground { land, recipe, habitat, keep_clear, blocked, trail }
    }

    /// Place layer `layer_index` cell by cell over the map (see the module docs).
    #[allow(clippy::too_many_arguments)]
    fn over(
        &self,
        props: &mut Props,
        layer_index: usize,
        seed: u64,
        layer_seed: u64,
        density: &[f32],
        sky: Option<&Sky>,
        zone_blocks: &ZoneBlocks,
    ) {
        let (land, habitat, layer) = (self.land, self.habitat, &self.recipe.scatter[layer_index]);
        let frame = land.ground.frame;
        let [x0, z0, x1, z1] = frame.bounds();
        let clump = layer.clumping.as_ref().map(|c| (Fractal::fbm(derive(layer_seed, salt("clumping")) as u32, 3), c));
        let stands = layer.groves.as_ref().map(|g| Stands::new(g, seed, &layer.name, [x0, z0, x1, z1]));
        let trunks = layer.edge.as_ref().map(|e| Trunks::new(props, land, e.tall));
        // The most the multipliers after the zone's density may raise it by (the others only
        // lower it): a cell whose roll misses this bound is passed over without asking them.
        let most = layer.clumping.as_ref().map_or(1.0, |c| 1.0 + c.amount)
            * layer.edge.as_ref().map_or(1.0, |e| 1.0 + (e.boost - 1.0));
        let taper = layer.groves.as_ref().map_or(0.0, |g| g.taper);
        // Cells close enough for the layer's smallest to stand as near each other as they may.
        let cell = layer.spacing * if taper > 0.0 { clamp(layer.scale[0], 0.4, 1.0) } else { 1.0 };
        let cols = ((x1 - x0) / cell).ceil() as usize;
        let rows = ((z1 - z0) / cell).ceil() as usize;
        // The blocks each column and row of cells may find their nearest samples in, and which
        // blocks hold any zone the layer grows in: a cell with none is passed over unasked.
        let allowed = density.iter().enumerate().filter(|&(_, &d)| d > 0.0).fold(0u64, |m, (z, _)| m | zone_bit(z));
        let open: Vec<bool> = zone_blocks.masks.iter().map(|&m| m & allowed != 0).collect();
        let span = |a: usize, b: usize| (a / ZONE_BLOCK, b / ZONE_BLOCK);
        let col_blocks: Vec<(usize, usize)> = (0..cols)
            .map(|c| span(frame.nearest(x0 + c as f32 * cell, z0).0, frame.nearest(x0 + (c as f32 + 1.0) * cell, z0).0))
            .collect();
        let row_blocks: Vec<(usize, usize)> = (0..rows)
            .map(|r| span(frame.nearest(x0, z0 + r as f32 * cell).1, frame.nearest(x0, z0 + (r as f32 + 1.0) * cell).1))
            .collect();

        for (row, &(b0, b1)) in row_blocks.iter().enumerate() {
            for (col, &(a0, a1)) in col_blocks.iter().enumerate() {
                if !(b0..=b1).any(|b| (a0..=a1).any(|a| open[b * zone_blocks.cols + a])) {
                    continue;
                }
                let mut rng = Random::seeded(derive(layer_seed, (row * cols + col) as u64));
                let (jx, jz, roll, scale, turn) =
                    (rng.next_f32(), rng.next_f32(), rng.next_f32(), rng.next_f32(), rng.next_f32());
                let (jx, jz, turn) = if layer.rows { (0.5, 0.5, 0.0) } else { (jx, jz, turn) };
                let x = x0 + (col as f32 + jx) * cell;
                let z = z0 + (row as f32 + jz) * cell;
                if x > x1 || z > z1 {
                    continue;
                }
                let (i, j) = frame.nearest(x, z);
                let index = land.zones.index(i, j);
                let mut p =
                    density[land.zones.data[index] as usize] * cell * cell * land.ramp_weight(layer.ramp, index);
                if p <= 0.0 || !self.allows(layer, index) || roll >= p * most {
                    continue;
                }
                // Each multiplier below is at most 1 but clumping's and the edge's (bounded by
                // `most`): asked from the cheapest, each may end the cell's chance.
                if let Some(niche) = &layer.niche {
                    p *= self.suit(niche, sky, index, x, z);
                    if roll >= p * most {
                        continue;
                    }
                }
                // How far the rock resting here ran past the foot, as a share (sorting by size).
                let mut ran = None;
                if let Some(f) = &layer.fall {
                    let (face, travel) = habitat.fallen(f, x, z);
                    let fell = smoothstep(0.0, f.full, face);
                    let bed = f.beds.map_or(0.0, |b| smoothstep(b[0], b[1], habitat.drained(x, z)));
                    p *= max(max(fell, bed), f.stray);
                    if roll >= p * most {
                        continue;
                    }
                    if fell >= bed && fell > f.stray {
                        ran = Some(smoothstep(0.0, 1.5 * f.runout, travel));
                    }
                }
                let mut grown = None;
                if let Some((stands, g)) = stands.as_ref().zip(layer.groves.as_ref()) {
                    let deep = stands.at(x, z);
                    // The young stand close out to the stand's very edge.
                    let full = if g.taper > 0.0 { lerp(deep, smoothstep(0.0, 0.3, deep), g.taper) } else { deep };
                    p *= min(g.open + (1.0 - g.open) * full, 1.0);
                    if roll >= p * most {
                        continue;
                    }
                    if g.taper > 0.0 {
                        grown = Some(if deep > 0.0 { 0.8 * deep + 0.2 * scale } else { 0.5 + 0.5 * scale });
                    }
                }
                if let Some((noise, c)) = &clump {
                    let n = clamp01(0.5 + 0.7 * noise.sample(x / c.scale, z / c.scale));
                    p *= lerp(1.0, 2.0 * smoothstep(0.3, 0.7, n), c.amount);
                }
                if let (Some(e), Some(trunks)) = (&layer.edge, &trunks) {
                    let near = trunks.at(x, z);
                    p *= if near < e.trees[0] { 0.0 } else { 1.0 + (e.boost - 1.0) * band(e.trees, near) };
                }
                if roll >= p {
                    continue;
                }
                let scale = match (ran, &layer.fall) {
                    (Some(t), Some(f)) => lerp(scale, t, f.sort),
                    _ => grown.map_or(scale, |g| lerp(scale, g, taper)),
                };
                let scale = lerp(layer.scale[0], layer.scale[1], scale);
                self.place(props, layer_index, Spot { x, z, index, scale, turn, host: None });
            }
        }
    }

    /// Place layer `layer_index` beside its `kin`'s hosts, each host's drawn from a stream of its own.
    fn beside(
        &self,
        props: &mut Props,
        layer_index: usize,
        kin: &Kin,
        layer_seed: u64,
        density: &[f32],
        sky: Option<&Sky>,
    ) {
        let (land, layer) = (self.land, &self.recipe.scatter[layer_index]);
        let frame = land.ground.frame;
        let [x0, z0, x1, z1] = frame.bounds();
        let hosts: Vec<bool> = self.recipe.scatter.iter().map(|l| kin.of.contains(&l.name)).collect();
        for host in 0..props.items.len() {
            let h = props.items[host];
            if !hosts[h.layer as usize] {
                continue;
            }
            let own = (u64::from(h.x.to_bits()) << 32) | u64::from(h.z.to_bits());
            let mut rng = Random::seeded(derive(layer_seed, own));
            if rng.next_f32() >= kin.chance {
                continue;
            }
            let theirs = &self.recipe.scatter[h.layer as usize];
            for _ in 0..kin.count[0] + rng.below(kin.count[1] - kin.count[0] + 1) {
                let (bearing, away, roll, scale, turn) =
                    (rng.next_f32(), rng.next_f32(), rng.next_f32(), rng.next_f32(), rng.next_f32());
                let scale = lerp(layer.scale[0], layer.scale[1], scale);
                let away = lerp(kin.away[0], kin.away[1], away) + layer.radius * scale;
                // Off its butt (its -X end), a little to either side of straight, or anywhere round it.
                let (bearing, reach) = if kin.end {
                    let long = theirs.rests.as_ref().map_or(0.0, |r| r.long);
                    let long = if long > 0.0 { long } else { theirs.radius };
                    (h.yaw / std::f32::consts::TAU + 0.5 + 0.1 * (bearing - 0.5), long * h.scale)
                } else {
                    (bearing, theirs.radius * h.scale)
                };
                let (sin, cos) = sin_cos_turns(bearing);
                let (x, z) = (h.x + cos * (reach + away), h.z - sin * (reach + away));
                if x < x0 || x > x1 || z < z0 || z > z1 {
                    continue;
                }
                let (i, j) = frame.nearest(x, z);
                let index = land.zones.index(i, j);
                let mut p = land.ramp_weight(layer.ramp, index);
                if density[land.zones.data[index] as usize] <= 0.0 || roll >= p || !self.allows(layer, index) {
                    continue;
                }
                if let Some(niche) = &layer.niche {
                    p *= self.suit(niche, sky, index, x, z);
                }
                if roll < p {
                    self.place(props, layer_index, Spot { x, z, index, scale, turn, host: Some(host as u32) });
                }
            }
        }
    }

    /// Whether `layer` may stand on sample `index` at all.
    fn allows(&self, layer: &ScatterLayer, index: usize) -> bool {
        let land = self.land;
        land.slope.data[index] <= layer.max_slope
            && layer.shore.is_none_or(|r| within(land.hydrology.shore.data[index], r))
            && self.habitat.settled(index) >= layer.settled
    }

    /// Put a prop of layer `layer_index` down at `spot`, unless something is in its way or the
    /// ground will not have it.
    fn place(&self, props: &mut Props, layer_index: usize, spot: Spot) {
        let (land, layer) = (self.land, &self.recipe.scatter[layer_index]);
        let Spot { x, z, index, scale, turn, host } = spot;
        let radius = layer.radius * scale;
        let blocked_by_clearing = self.keep_clear.iter().any(|c| {
            let (dx, dz) = (c.x - x, c.z - z);
            let r = c.radius + radius;
            dx * dx + dz * dz < r * r
        });
        if blocked_by_clearing
            || self.blocked.is_some_and(|b| touches(b, land.ground.frame, x, z, radius))
            || (layer.settled > 0.0 && self.habitat.settled(index) < layer.settled + radius)
            || (layer.solid && self.trail.is_some_and(|(d, half)| d.data[index] < half + radius + OFF_TRAIL))
        {
            return;
        }
        // Every prop it must keep its distance from lies within this of it (each test below
        // is exact; which comes first does not matter).
        let sized = layer.groves.as_ref().is_some_and(|g| g.taper > 0.0);
        let widest = if sized { layer.spacing * layer.scale[1] } else { layer.spacing };
        let reach = radius + max(layer.clearance, widest) + props.largest;
        let crowded = props.index.any(x, z, reach, |item| {
            let q = &props.items[item as usize];
            let (dx, dz) = (q.x - x, q.z - z);
            let d2 = dx * dx + dz * dz;
            if q.layer as usize == layer_index {
                // Its rows keep it apart.
                if layer.rows {
                    return false;
                }
                let apart = if sized { layer.spacing * 0.5 * (scale + q.scale) } else { layer.spacing };
                d2 < apart * apart
            } else if host == Some(item) {
                false
            } else {
                let r = radius + props.radius(q) + layer.clearance;
                d2 < r * r
            }
        });
        if crowded {
            return;
        }
        let (base, turn) = match &layer.rests {
            None => (land.ground.height_at(x, z), turn),
            Some(rests) => match self.rest(rests, layer, x, z, scale, turn) {
                Some(lain) => lain,
                None => return,
            },
        };
        let y = base - layer.sink * scale;
        props.push(Prop { layer: layer_index as u16, x, y, z, scale, yaw: turn * std::f32::consts::TAU });
    }

    /// The ground a thing that `rests` is let down to at `(x, z)`, and how it is turned there; none
    /// where the slope would bury too much of it.
    fn rest(&self, rests: &Rests, layer: &ScatterLayer, x: f32, z: f32, scale: f32, turn: f32) -> Option<(f32, f32)> {
        let ground = &self.land.ground;
        let foot = layer.radius * scale * FOOT;
        // The lowest and the highest ground under what of it has been looked at.
        let mut span = (f32::MAX, f32::MIN);
        let under = |(low, high): (f32, f32), dx: f32, dz: f32| {
            let h = ground.height_at(x + dx, z + dz);
            (min(low, h), max(high, h))
        };
        let turn = if rests.long > 0.0 {
            // Along the contour, one way or the other: its slope across the length of its foot.
            let (gx, gz) = (
                ground.height_at(x + foot, z) - ground.height_at(x - foot, z),
                ground.height_at(x, z + foot) - ground.height_at(x, z - foot),
            );
            let lain = if gx * gx + gz * gz < 0.0025 * foot * foot {
                turn
            } else {
                let half = if turn < 0.5 { 0.0 } else { 0.5 };
                turns(-gz, -gx) + half + 0.1 * (2.0 * (turn - half) - 0.5)
            };
            let lain = lain - lain.floor();
            let (sin, cos) = sin_cos_turns(lain);
            let (long, wide) = (rests.long * scale, foot * 0.3);
            for along in [-0.85, -0.4, 0.0, 0.4, 0.85] {
                for across in [-wide, 0.0, wide] {
                    span = under(span, cos * along * long + sin * across, cos * across - sin * along * long);
                }
            }
            lain
        } else {
            span = under(span, 0.0, 0.0);
            turn
        };
        // It lies on the lowest ground under it: what is long under its length, and no more than
        // [`OFF_SIDE`] over the ground off its side.
        let bed = span.0;
        for k in 0..8 {
            let (sin, cos) = sin_cos_turns(k as f32 / 8.0);
            span = under(span, cos * foot, sin * foot);
        }
        let (low, high) = span;
        let bed = if rests.long > 0.0 { min(bed, low + OFF_SIDE) } else { low };
        (high - bed <= rests.bury * layer.height * scale).then_some((bed, turn))
    }

    /// How well a point (sample `index` of the land's grid) suits a niche, 0..1: the product of every
    /// band it asks for.
    fn suit(&self, niche: &Niche, sky: Option<&Sky>, index: usize, x: f32, z: f32) -> f32 {
        let (land, habitat) = (self.land, self.habitat);
        let mut s = 1.0;
        let mut ask = |b: Option<Band>, value: &dyn Fn() -> f32| {
            if let Some(b) = b
                && s > 0.0
            {
                s *= band(b, value());
            }
        };
        ask(niche.moisture, &|| land.moisture.data[index]);
        ask(niche.slope, &|| land.slope.data[index]);
        ask(niche.shore, &|| land.hydrology.shore.data[index]);
        ask(niche.path, &|| self.trail.map_or(FAR, |(d, _)| d.data[index]));
        ask(niche.floor, &|| land.course.as_ref().map_or(FAR, |c| c.beyond.data[index]));
        ask(niche.view, &|| land.course.as_ref().and_then(|c| c.view.as_ref()).map_or(FAR, |v| v.data[index]));
        ask(niche.height, &|| habitat.height_share(land.ground.heights.data[index]));
        ask(niche.above, &|| habitat.above(x, z));
        ask(niche.drained, &|| habitat.drained(x, z));
        ask(niche.light, &|| sky.map_or(1.0, |s| s.at(x, z)));
        s
    }
}

/// Lobes a stand is made of, round its parent.
const LOBES: usize = 3;

/// The stands of a [`Groves`] layer: parents on a jittered grid anchored on the world's origin (so
/// a stand stays where it is whatever size the map), each cell's drawn from its own stream.
struct Stands {
    spacing: f32,
    /// How many cells round a point's own may hold a stand reaching it.
    reach: i32,
    /// The first cell held, and how many across.
    first: [i32; 2],
    cols: i32,
    rows: i32,
    /// Each held cell's lobes (`[x, z, radius]`), if it has a stand.
    cells: Vec<Option<[[f32; 3]; LOBES]>>,
}

impl Stands {
    /// The stands of `g` (for layer `layer`) reaching anywhere within `bounds`.
    fn new(g: &Groves, seed: u64, layer: &str, [x0, z0, x1, z1]: [f32; 4]) -> Stands {
        let group = g.group.as_deref().unwrap_or(layer);
        let seed = derive(seed, salt(&format!("groves {group}")));
        let reach = (1.4 * g.radius[1] / g.spacing).ceil() as i32;
        let cell = |v: f32| (v / g.spacing).floor() as i32;
        let first = [cell(x0) - reach, cell(z0) - reach];
        let (cols, rows) = (cell(x1) + reach + 1 - first[0], cell(z1) + reach + 1 - first[1]);
        let mut cells = Vec::with_capacity((cols * rows) as usize);
        for cz in first[1]..first[1] + rows {
            for cx in first[0]..first[0] + cols {
                let mut rng = Random::seeded(derive(seed, hash2(seed as u32, cx, cz) as u64));
                if rng.next_f32() >= g.chance {
                    cells.push(None);
                    continue;
                }
                let x = (cx as f32 + rng.next_f32()) * g.spacing;
                let z = (cz as f32 + rng.next_f32()) * g.spacing;
                let r = lerp(g.radius[0], g.radius[1], rng.next_f32());
                let mut lobes = [[x, z, r]; LOBES];
                for lobe in &mut lobes[1..] {
                    let (u, v, w) = (rng.next_f32(), rng.next_f32(), rng.next_f32());
                    *lobe = [x + (u - 0.5) * 1.2 * r, z + (v - 0.5) * 1.2 * r, r * lerp(0.45, 0.8, w)];
                }
                cells.push(Some(lobes));
            }
        }
        Stands { spacing: g.spacing, reach, first, cols, rows, cells }
    }

    /// How deep in a stand a point is, 0 (outside every one) to 1 (near a parent): offspring thin
    /// out from half a lobe's radius to none at its edge.
    fn at(&self, x: f32, z: f32) -> f32 {
        let cx = (x / self.spacing).floor() as i32 - self.first[0];
        let cz = (z / self.spacing).floor() as i32 - self.first[1];
        let mut most = 0.0f32;
        for b in (cz - self.reach).max(0)..=(cz + self.reach).min(self.rows - 1) {
            for a in (cx - self.reach).max(0)..=(cx + self.reach).min(self.cols - 1) {
                let Some(lobes) = &self.cells[(b * self.cols + a) as usize] else { continue };
                for &[lx, lz, r] in lobes {
                    let d2 = (x - lx) * (x - lx) + (z - lz) * (z - lz);
                    if d2 < r * r {
                        most = max(most, 1.0 - smoothstep(0.5 * r, r, d2.sqrt()));
                    }
                }
            }
        }
        most
    }
}

/// Side of [`ZoneBlocks`]' blocks, samples.
const ZONE_BLOCK: usize = 8;

/// Zone `z`'s bit in a mask of zones (bit 63 for zone 63 and every one after it).
fn zone_bit(z: usize) -> u64 {
    1 << z.min(63)
}

/// Which zones lie in each block of [`ZONE_BLOCK`] × [`ZONE_BLOCK`] samples of the land, a mask
/// each ([`zone_bit`]): so a layer passes over the cells where none of its zones can be without
/// drawing their numbers (every cell's stream is its own, so the rest stand as they would).
struct ZoneBlocks {
    cols: usize,
    masks: Vec<u64>,
}

impl ZoneBlocks {
    fn new(land: &Land) -> ZoneBlocks {
        let (nx, nz) = (land.zones.nx, land.zones.nz);
        let (cols, rows) = (nx.div_ceil(ZONE_BLOCK), nz.div_ceil(ZONE_BLOCK));
        let mut masks = vec![0u64; cols * rows];
        for j in 0..nz {
            let row = (j / ZONE_BLOCK) * cols;
            for (i, &z) in land.zones.data[j * nx..(j + 1) * nx].iter().enumerate() {
                masks[row + i / ZONE_BLOCK] |= zone_bit(z as usize);
            }
        }
        ZoneBlocks { cols, masks }
    }
}

/// Side of [`Trunks`]' cells, metres.
const TRUNK_CELL: f32 = 4.0;

/// The distance to the nearest trunk of the props placed so far at least `tall` high, on a grid
/// of [`TRUNK_CELL`] metres: exact at the samples round each trunk, carried on from there by a
/// two-pass chamfer (at most about 8% over).
struct Trunks {
    frame: Frame,
    distance: Grid<f32>,
}

impl Trunks {
    fn new(props: &Props, land: &Land, tall: f32) -> Trunks {
        let frame = Frame::centred(land.recipe.size, TRUNK_CELL);
        let (nx, nz, c) = (frame.nx, frame.nz, frame.cell);
        let mut d = vec![f32::MAX; nx * nz];
        for p in props.items.iter().filter(|p| props.height(p) >= tall) {
            let (i, j) = frame.nearest(p.x, p.z);
            for b in j.saturating_sub(1)..(j + 2).min(nz) {
                for a in i.saturating_sub(1)..(i + 2).min(nx) {
                    let [x, z] = frame.position(a, b);
                    let e = ((x - p.x) * (x - p.x) + (z - p.z) * (z - p.z)).sqrt();
                    d[b * nx + a] = min(d[b * nx + a], e);
                }
            }
        }
        let diagonal = c * std::f32::consts::SQRT_2;
        for j in 0..nz {
            for i in 0..nx {
                let k = j * nx + i;
                let mut v = d[k];
                if i > 0 {
                    v = min(v, d[k - 1] + c);
                }
                if j > 0 {
                    v = min(v, d[k - nx] + c);
                    if i > 0 {
                        v = min(v, d[k - nx - 1] + diagonal);
                    }
                    if i + 1 < nx {
                        v = min(v, d[k - nx + 1] + diagonal);
                    }
                }
                d[k] = v;
            }
        }
        for j in (0..nz).rev() {
            for i in (0..nx).rev() {
                let k = j * nx + i;
                let mut v = d[k];
                if i + 1 < nx {
                    v = min(v, d[k + 1] + c);
                }
                if j + 1 < nz {
                    v = min(v, d[k + nx] + c);
                    if i + 1 < nx {
                        v = min(v, d[k + nx + 1] + diagonal);
                    }
                    if i > 0 {
                        v = min(v, d[k + nx - 1] + diagonal);
                    }
                }
                d[k] = v;
            }
        }
        Trunks { frame, distance: Grid { nx, nz, data: d } }
    }

    /// Distance from a point to the nearest trunk, metres.
    fn at(&self, x: f32, z: f32) -> f32 {
        bilinear(&self.frame, &self.distance, x, z)
    }
}

/// Side of [`Sky`]'s cells, metres.
const SKY_CELL: f32 = 2.0;
/// How tall what shades the ground is at least, metres; how far its crown reaches, as a share of its
/// height; and how much of the sky one crown takes.
const SHADES: f32 = 3.0;
const CROWN: f32 = 0.3;
const TAKES: f32 = 0.8;

/// How much of the sky the crowns of the props placed so far leave the ground, 0..1 (1 in the open),
/// on a grid of [`SKY_CELL`] metres: what is under one crown has a fifth of it, under two a twenty-fifth.
struct Sky {
    frame: Frame,
    open: Grid<f32>,
}

impl Sky {
    fn new(props: &Props, land: &Land) -> Sky {
        let frame = Frame::centred(land.recipe.size, SKY_CELL);
        let mut open = Grid::new(frame.nx, frame.nz, 1.0f32);
        for p in props.items.iter().filter(|p| props.height(p) >= SHADES) {
            let crown = CROWN * props.height(p);
            let reach = 1.3 * crown;
            let (i0, j0) = frame.nearest(p.x - reach, p.z - reach);
            let (i1, j1) = frame.nearest(p.x + reach, p.z + reach);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let [x, z] = frame.position(i, j);
                    let d = ((x - p.x) * (x - p.x) + (z - p.z) * (z - p.z)).sqrt();
                    let k = open.index(i, j);
                    open.data[k] *= 1.0 - TAKES * (1.0 - smoothstep(0.6 * crown, reach, d));
                }
            }
        }
        Sky { frame, open }
    }

    fn at(&self, x: f32, z: f32) -> f32 {
        bilinear(&self.frame, &self.open, x, z)
    }
}

/// Whether any sample within `radius` (and half a cell) of `(x, z)` is marked in `grid`.
fn touches(grid: &Grid<bool>, frame: crate::grid::Frame, x: f32, z: f32, radius: f32) -> bool {
    let reach = radius + frame.cell * 0.5;
    let (i0, j0) = frame.nearest(x - reach, z - reach);
    let (i1, j1) = frame.nearest(x + reach, z + reach);
    (j0..=j1).any(|j| (i0..=i1).any(|i| grid.get(i, j)))
}

/// A uniform grid of buckets over the map, holding prop indices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Buckets {
    origin: [f32; 2],
    size: f32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

impl Buckets {
    const SIZE: f32 = 8.0;

    fn new(land: &Land) -> Self {
        let [x0, z0, x1, z1] = land.ground.frame.bounds();
        let cols = ((x1 - x0) / Self::SIZE).ceil() as usize + 1;
        let rows = ((z1 - z0) / Self::SIZE).ceil() as usize + 1;
        Buckets { origin: [x0, z0], size: Self::SIZE, cols, rows, cells: vec![Vec::new(); cols * rows] }
    }

    fn cell(&self, x: f32, z: f32) -> (usize, usize) {
        let c = ((x - self.origin[0]) / self.size).floor();
        let r = ((z - self.origin[1]) / self.size).floor();
        (c.clamp(0.0, (self.cols - 1) as f32) as usize, r.clamp(0.0, (self.rows - 1) as f32) as usize)
    }

    fn insert(&mut self, item: u32, x: f32, z: f32) {
        let (c, r) = self.cell(x, z);
        self.cells[r * self.cols + c].push(item);
    }

    /// Whether `f` holds for any item in the buckets within `reach` of `(x, z)` (it stops at the
    /// first).
    fn any(&self, x: f32, z: f32, reach: f32, mut f: impl FnMut(u32) -> bool) -> bool {
        let (c0, r0) = self.cell(x - reach, z - reach);
        let (c1, r1) = self.cell(x + reach, z + reach);
        (r0..=r1).any(|r| (c0..=c1).any(|c| self.cells[r * self.cols + c].iter().any(|&item| f(item))))
    }

    fn visit(&self, x: f32, z: f32, reach: f32, mut f: impl FnMut(u32)) {
        let (c0, r0) = self.cell(x - reach, z - reach);
        let (c1, r1) = self.cell(x + reach, z + reach);
        for r in r0..=r1 {
            for c in c0..=c1 {
                for &item in &self.cells[r * self.cols + c] {
                    f(item);
                }
            }
        }
    }
}
