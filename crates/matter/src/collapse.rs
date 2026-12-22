//! Collapse: matter that no longer holds to anything falls.
//!
//! **What holds.** Solid voxels touching across a face are one body of matter. A body holds if
//! it reaches an **anchor**: bedrock, the bottom of the kept range, the map's edge, or any voxel
//! of a brick column nothing was ever dug, filled or stamped in (untouched ground stands on
//! bedrock by construction). Stamps hold through the ground they stand in: a tower's foot is in
//! the same columns as the ground under it, which reaches bedrock a few metres down. A body that
//! reaches no anchor is an **island**, and falls.
//!
//! **Where to look.** Only a dig can cut a body loose, and only next to what it took out: after a
//! dig the game queues the bricks it changed ([`unsettle`]: one small [`Unsettled`] row each).
//! [`settle`] takes queued bricks in order and flood-fills from every solid voxel of each (and of
//! the one-voxel shell around it) that has an empty face, depth first and downward first, so
//! ground finds bedrock in a dozen steps. Every voxel is visited at most once per pass, and what
//! a search found (anchored, or an island) is remembered for the searches after it.
//!
//! **Bounded.** A search that grows past [`Budget::island`] voxels without an anchor is assumed
//! anchored (a floating platform that large is a level's design, not a collapse). A pass stops
//! taking bricks once it has visited [`Budget::per_tick`] voxels (it always finishes the first),
//! leaving the rest queued for the next tick: a big collapse spreads over ticks, the same on every
//! machine. Islands are removed from the matter at once ([`Matter::remove`]) and returned
//! ([`Island`]: its voxels and what each was, how many, its bounds, its volume by material, its
//! centre) for the game to turn into whatever falls; [`Island::lump`] packs one as a dense box
//! (`lump`), what a falling mass is drawn from.

use std::collections::BTreeMap;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{Component, EntityId, World};
use serde::{Deserialize, Serialize};

use crate::base::Base;
use crate::state::Matter;
use crate::{BEDROCK, BRICK, BRICK_VOXELS, FULL, MATERIALS, fill, index, material, split};

/// A brick whose matter may have lost its hold (it was dug), waiting for [`settle`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Unsettled {
    pub brick: [i32; 3],
    #[serde(skip)]
    pub _pad: u32,
}

impl Component for Unsettled {
    const NAME: &'static str = "matter.Unsettled";
}

/// How much one [`settle`] pass may do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// Voxels visited before the pass stops taking bricks.
    pub per_tick: usize,
    /// The largest island looked for: a search past this many voxels is assumed anchored.
    pub island: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { per_tick: 60_000, island: 24_000 }
    }
}

/// A body of matter that held to nothing, as it was before it was removed.
#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    /// Its voxels, in the order they were found...
    pub voxels: Vec<[i32; 3]>,
    /// ...and what each was (material and fill), as it was before it was removed.
    pub values: Vec<u8>,
    /// The voxel box it fills, `[min, max]` inclusive.
    pub min: [i32; 3],
    pub max: [i32; 3],
    /// The same in the world.
    pub bounds: Aabb,
    /// Cubic metres of it, by material.
    pub volume: [f32; MATERIALS],
    /// Where its matter's middle is (each voxel weighed by how full it is).
    pub center: Vec3,
}

impl Island {
    pub fn count(&self) -> usize {
        self.voxels.len()
    }

    /// All of it, cubic metres.
    pub fn total(&self) -> f32 {
        self.volume.iter().sum()
    }

    /// The material most of it is (the lowest index among equals).
    pub fn material(&self) -> u8 {
        let mut best = 0;
        for m in 1..MATERIALS {
            if self.volume[m] > self.volume[best] {
                best = m;
            }
        }
        best as u8
    }
}

/// What one [`settle`] pass did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settled {
    /// Islands found (and removed), in the order found.
    pub islands: Vec<Island>,
    /// Voxels visited.
    pub visited: usize,
    /// Bricks looked at, and still queued after it.
    pub bricks: usize,
    pub left: usize,
}

/// Queue `bricks` (brick coordinates) for [`settle`], each once.
pub fn unsettle(world: &mut World, bricks: &[[i32; 3]]) {
    if bricks.is_empty() {
        return;
    }
    let mut queued: Vec<[i32; 3]> = world.iter::<Unsettled>().map(|(_, u)| u.brick).collect();
    queued.sort_unstable();
    for &c in bricks {
        if queued.binary_search(&c).is_err() {
            let e = world.spawn();
            world.insert(e, Unsettled { brick: c, _pad: 0 });
            let at = queued.partition_point(|q| *q < c);
            queued.insert(at, c);
        }
    }
}

/// Whether any brick is queued.
pub fn unsettled(world: &World) -> bool {
    world.iter::<Unsettled>().next().is_some()
}

/// One collapse pass over the queued bricks (see the module docs): islands are removed from
/// `world`'s matter (as of `tick`) and returned.
pub fn settle(world: &mut World, base: &Arc<Base>, budget: Budget, tick: u64) -> Settled {
    let queue: Vec<(EntityId, [i32; 3])> = world.iter::<Unsettled>().map(|(e, u)| (e, u.brick)).collect();
    let mut out = Settled::default();
    if queue.is_empty() {
        return out;
    }
    let matter = Matter::of(world, base.clone());
    let mut search = Search::new(&matter, budget.island);
    let mut done = Vec::new();
    for (e, c) in &queue {
        if !done.is_empty() && search.visited >= budget.per_tick {
            break;
        }
        search.brick(*c, &mut out.islands);
        done.push(*e);
    }
    out.visited = search.visited;
    out.bricks = done.len();
    out.left = queue.len() - done.len();
    drop(search);
    world.despawn_many(&done);
    let voxels: Vec<[i32; 3]> = out.islands.iter().flat_map(|i| i.voxels.iter().copied()).collect();
    if !voxels.is_empty() {
        Matter::remove(world, base, &voxels, tick);
    }
    out
}

const UNSEEN: u8 = 0;
const ANCHORED: u8 = 1;
const OPEN: u8 = 2;
const FALLING: u8 = 3;

/// A brick as one pass reads it: its voxels, what the pass found of each, and whether its column
/// is untouched ground (anchored throughout).
struct Slot {
    voxels: Arc<[u8]>,
    state: Vec<u8>,
    ground: bool,
}

struct Search<'a> {
    matter: &'a Matter,
    base: &'a Base,
    slots: BTreeMap<[i32; 3], Slot>,
    limit: usize,
    visited: usize,
    stack: Vec<[i32; 3]>,
    found: Vec<[i32; 3]>,
}

/// What is at a voxel, for a search.
enum At {
    /// Empty, or beyond the top.
    Empty,
    /// Holds whatever touches it.
    Anchor,
    /// Solid, with what the pass knows of it.
    Solid(u8),
}

impl<'a> Search<'a> {
    fn new(matter: &'a Matter, limit: usize) -> Search<'a> {
        Search {
            matter,
            base: matter.base(),
            slots: BTreeMap::new(),
            limit: limit.max(1),
            visited: 0,
            stack: Vec::new(),
            found: Vec::new(),
        }
    }

    fn slot(&mut self, c: [i32; 3]) -> &mut Slot {
        let (matter, base) = (self.matter, self.base);
        self.slots.entry(c).or_insert_with(|| {
            let ground = !matter.slow(c[0] * BRICK, c[2] * BRICK);
            let voxels = if ground { base.brick(c) } else { matter.brick(c) };
            Slot { state: if ground { Vec::new() } else { vec![UNSEEN; BRICK_VOXELS] }, voxels, ground }
        })
    }

    fn at(&mut self, v: [i32; 3]) -> At {
        let e = self.base.extent;
        if v[1] >= e.max[1] {
            return At::Empty;
        }
        if v[1] < e.min[1] || v[0] < e.min[0] || v[0] >= e.max[0] || v[2] < e.min[2] || v[2] >= e.max[2] {
            return At::Anchor;
        }
        let (bx, lx) = split(v[0]);
        let (by, ly) = split(v[1]);
        let (bz, lz) = split(v[2]);
        let slot = self.slot([bx, by, bz]);
        let i = index(lx, ly, lz);
        let voxel = slot.voxels[i];
        if fill(voxel) == 0 {
            At::Empty
        } else if slot.ground || material(voxel) == BEDROCK {
            At::Anchor
        } else {
            At::Solid(slot.state[i])
        }
    }

    fn mark(&mut self, v: [i32; 3], state: u8) {
        let (bx, lx) = split(v[0]);
        let (by, ly) = split(v[1]);
        let (bz, lz) = split(v[2]);
        let slot = self.slot([bx, by, bz]);
        if !slot.ground {
            slot.state[index(lx, ly, lz)] = state;
        }
    }

    /// Search from every solid voxel with an empty face in brick `c` and the shell around it.
    fn brick(&mut self, c: [i32; 3], islands: &mut Vec<Island>) {
        if self.slot(c).ground {
            return;
        }
        let o = [c[0] * BRICK, c[1] * BRICK, c[2] * BRICK];
        for z in -1..=BRICK {
            for x in -1..=BRICK {
                for y in -1..=BRICK {
                    let v = [o[0] + x, o[1] + y, o[2] + z];
                    if !matches!(self.at(v), At::Solid(UNSEEN)) {
                        continue;
                    }
                    let open = NEIGHBOURS
                        .iter()
                        .any(|d| matches!(self.at([v[0] + d[0], v[1] + d[1], v[2] + d[2]]), At::Empty));
                    if open && let Some(island) = self.flood(v) {
                        islands.push(island);
                    }
                }
            }
        }
    }

    /// The body of matter `seed` is in: `None` if it holds, else the island (marked as falling).
    fn flood(&mut self, seed: [i32; 3]) -> Option<Island> {
        self.stack.clear();
        self.found.clear();
        self.stack.push(seed);
        self.found.push(seed);
        self.mark(seed, OPEN);
        let mut anchored = false;
        'search: while let Some(v) = self.stack.pop() {
            for d in NEIGHBOURS {
                let n = [v[0] + d[0], v[1] + d[1], v[2] + d[2]];
                match self.at(n) {
                    At::Empty | At::Solid(OPEN) | At::Solid(FALLING) => {}
                    At::Anchor | At::Solid(ANCHORED) => {
                        anchored = true;
                        break 'search;
                    }
                    At::Solid(_) => {
                        self.mark(n, OPEN);
                        self.stack.push(n);
                        self.found.push(n);
                        if self.found.len() > self.limit {
                            anchored = true;
                            break 'search;
                        }
                    }
                }
            }
        }
        self.visited += self.found.len();
        let found = std::mem::take(&mut self.found);
        let state = if anchored { ANCHORED } else { FALLING };
        for &v in &found {
            self.mark(v, state);
        }
        let island = (!anchored).then(|| self.island(&found));
        self.found = found;
        island
    }

    fn island(&mut self, voxels: &[[i32; 3]]) -> Island {
        let s = self.base.config.voxel;
        let unit = s * s * s / if integra_kernel::fault!("matter.island_volume_over_16") { 16.0 } else { FULL as f32 };
        let (mut min, mut max) = (voxels[0], voxels[0]);
        let mut volume = [0.0f32; MATERIALS];
        let (mut sum, mut weight) = (Vec3::ZERO, 0.0f32);
        let mut values = Vec::with_capacity(voxels.len());
        for &v in voxels {
            for a in 0..3 {
                min[a] = if v[a] < min[a] { v[a] } else { min[a] };
                max[a] = if v[a] > max[a] { v[a] } else { max[a] };
            }
            let (bx, lx) = split(v[0]);
            let (by, ly) = split(v[1]);
            let (bz, lz) = split(v[2]);
            let voxel = self.slot([bx, by, bz]).voxels[index(lx, ly, lz)];
            values.push(voxel);
            let f = fill(voxel) as f32;
            volume[material(voxel) as usize] += f * unit;
            let middle =
                Vec3::new((v[0] as f32 + 0.5) * s, (v[1] as f32 + 0.5 * f / FULL as f32) * s, (v[2] as f32 + 0.5) * s);
            sum += middle * f;
            weight += f;
        }
        let corner = |v: [i32; 3]| Vec3::new(v[0] as f32 * s, v[1] as f32 * s, v[2] as f32 * s);
        Island {
            voxels: voxels.to_vec(),
            values,
            min,
            max,
            bounds: Aabb { min: corner(min), max: corner([max[0] + 1, max[1] + 1, max[2] + 1]) },
            volume,
            center: if weight > 0.0 { sum * (1.0 / weight) } else { corner(min) },
        }
    }
}

/// Faces, pushed in this order: the last (down) is searched first, so ground finds bedrock fast.
const NEIGHBOURS: [[i32; 3]; 6] = [[0, 1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]];
