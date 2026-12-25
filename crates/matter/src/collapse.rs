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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{Component, EntityId, World};
use serde::{Deserialize, Serialize};

use crate::base::Base;
use crate::state::{Matter, corner};
use crate::{BEDROCK, BRICK, BRICK_VOXELS, FULL, MATERIALS, fill, index, material};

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
    let mut queued: BTreeSet<[i32; 3]> = world.iter::<Unsettled>().map(|(_, u)| u.brick).collect();
    for &c in bricks {
        if queued.insert(c) {
            let e = world.spawn();
            world.insert(e, Unsettled { brick: c, _pad: 0 });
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

/// What a pass knows of a voxel: empty (or beyond the top); holding what touches it (an anchor, or
/// found to reach one); solid and not looked at; in the search under way; in an island.
const EMPTY: u8 = 0;
const HOLDS: u8 = 1;
const UNSEEN: u8 = 2;
const OPEN: u8 = 3;
const FALLING: u8 = 4;

/// A brick as one pass reads it.
struct Slot {
    at: [i32; 3],
    /// Whether its column is untouched ground, anchored throughout.
    ground: bool,
    /// What is known of each voxel.
    states: Box<[u8; BRICK_VOXELS]>,
    /// Its voxels (none for ground, which never falls).
    voxels: Option<Arc<[u8]>>,
    /// The slots of the bricks over its faces, in the order of [`FACES`], plus one (0: not looked
    /// up).
    near: [u32; 6],
}

/// A voxel: its slot, and its place there ([`index`]).
#[derive(Clone, Copy)]
struct Place {
    slot: u32,
    at: u32,
}

/// A step over a face: to the brick `to` from the places that are `edge` under `mask`, and how
/// far it is to the next voxel's place inside one.
struct Face {
    to: [i32; 3],
    mask: u32,
    edge: u32,
    step: i32,
}

const fn face(to: [i32; 3], mask: u32, edge: u32, step: i32) -> Face {
    Face { to, mask, edge, step }
}

/// Pushed in this order: the last (down) is searched first, so ground finds bedrock fast.
const FACES: [Face; 6] = [
    face([0, 1, 0], 0x00f, 0x00f, 1),
    face([1, 0, 0], 0x0f0, 0x0f0, 16),
    face([-1, 0, 0], 0x0f0, 0, -16),
    face([0, 0, 1], 0xf00, 0xf00, 256),
    face([0, 0, -1], 0xf00, 0, -256),
    face([0, -1, 0], 0x00f, 0, -1),
];

struct Search<'a> {
    matter: &'a Matter,
    slots: Vec<Slot>,
    by_brick: BTreeMap<[i32; 3], u32>,
    limit: usize,
    visited: usize,
    stack: Vec<Place>,
    found: Vec<Place>,
}

impl<'a> Search<'a> {
    fn new(matter: &'a Matter, limit: usize) -> Search<'a> {
        Search {
            matter,
            slots: Vec::new(),
            by_brick: BTreeMap::new(),
            limit: limit.max(1),
            visited: 0,
            stack: Vec::new(),
            found: Vec::new(),
        }
    }

    /// The slot of the brick at `c`, read if it was not.
    fn slot(&mut self, c: [i32; 3]) -> u32 {
        if let Some(&slot) = self.by_brick.get(&c) {
            return slot;
        }
        let base = self.matter.base();
        let extent = base.extent;
        let ground = !self.matter.slow(c[0] * BRICK, c[2] * BRICK);
        let mut states = Box::new([EMPTY; BRICK_VOXELS]);
        let mut voxels = None;
        let first = c.map(|a| a * BRICK);
        let last = first.map(|a| a + BRICK - 1);
        let beside = [0, 2].into_iter().any(|a| last[a] < extent.min[a] || first[a] >= extent.max[a]);
        if beside {
            // Beside the map, where only what lies over it is empty (below).
        } else if ground {
            for (n, column) in states.as_chunks_mut::<{ BRICK as usize }>().0.iter_mut().enumerate() {
                let height = base.height(first[0] + n as i32 % BRICK, first[2] + n as i32 / BRICK);
                for (state, j) in column.iter_mut().zip(first[1]..) {
                    *state = if base.ground_fill(height, j) == 0 { EMPTY } else { HOLDS };
                }
            }
        } else {
            let brick = self.matter.brick(c);
            for (state, &v) in states.iter_mut().zip(&brick[..]) {
                *state = match (fill(v), material(v)) {
                    (0, _) => EMPTY,
                    (_, BEDROCK) => HOLDS,
                    _ => UNSEEN,
                };
            }
            voxels = Some(brick);
        }
        if !extent.contains(first) || !extent.contains(last) {
            // Over the extent all is air; beside and under it, what holds.
            for (i, state) in states.iter_mut().enumerate() {
                let at = i as i32;
                let v = [first[0] + (at >> 4 & 15), first[1] + (at & 15), first[2] + (at >> 8)];
                if v[1] >= extent.max[1] {
                    *state = EMPTY;
                } else if !extent.contains(v) {
                    *state = HOLDS;
                }
            }
        }
        let slot = self.slots.len() as u32;
        self.slots.push(Slot { at: c, ground, states, voxels, near: [0; 6] });
        self.by_brick.insert(c, slot);
        slot
    }

    #[inline]
    fn state(&self, p: Place) -> u8 {
        self.slots[p.slot as usize].states[p.at as usize]
    }

    #[inline]
    fn mark(&mut self, p: Place, state: u8) {
        self.slots[p.slot as usize].states[p.at as usize] = state;
    }

    /// The voxel over face `f` of `p`.
    #[inline]
    fn over(&mut self, p: Place, f: usize) -> Place {
        let face = &FACES[f];
        if p.at & face.mask != face.edge {
            return Place { slot: p.slot, at: p.at.wrapping_add_signed(face.step) };
        }
        let near = match self.slots[p.slot as usize].near[f] {
            0 => {
                let at = self.slots[p.slot as usize].at;
                let near = self.slot([at[0] + face.to[0], at[1] + face.to[1], at[2] + face.to[2]]) + 1;
                self.slots[p.slot as usize].near[f] = near;
                near
            }
            near => near,
        };
        // The other end of the row.
        Place { slot: near - 1, at: p.at.wrapping_add_signed(-15 * face.step) }
    }

    /// Search from every solid voxel with an empty face in brick `c` and the shell around it.
    fn brick(&mut self, c: [i32; 3], islands: &mut Vec<Island>) {
        let here = self.slot(c);
        if self.slots[here as usize].ground {
            return;
        }
        let mut around = [0; 27];
        for (i, slot) in (0..).zip(&mut around) {
            *slot = self.slot([c[0] + i / 3 % 3 - 1, c[1] + i % 3 - 1, c[2] + i / 9 - 1]);
        }
        for z in BRICK - 1..=2 * BRICK {
            for x in BRICK - 1..=2 * BRICK {
                for y in BRICK - 1..=2 * BRICK {
                    let slot = around[((z >> 4) * 9 + (x >> 4) * 3 + (y >> 4)) as usize];
                    let v = Place { slot, at: index(x & 15, y & 15, z & 15) as u32 };
                    if self.state(v) != UNSEEN {
                        continue;
                    }
                    let open = (0..FACES.len()).any(|f| {
                        let n = self.over(v, f);
                        self.state(n) == EMPTY
                    });
                    if open && !self.holds(v) {
                        islands.push(self.island());
                    }
                }
            }
        }
    }

    /// Whether the body of matter `seed` is in holds; if not, it is what is `found`, marked as
    /// falling.
    fn holds(&mut self, seed: Place) -> bool {
        self.stack.clear();
        self.found.clear();
        self.stack.push(seed);
        self.found.push(seed);
        self.mark(seed, OPEN);
        let mut holds = false;
        'search: while let Some(v) = self.stack.pop() {
            for f in 0..FACES.len() {
                let n = self.over(v, f);
                match self.state(n) {
                    HOLDS => {
                        holds = true;
                        break 'search;
                    }
                    UNSEEN => {
                        self.mark(n, OPEN);
                        self.stack.push(n);
                        self.found.push(n);
                        if self.found.len() > self.limit {
                            holds = true;
                            break 'search;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.visited += self.found.len();
        for i in 0..self.found.len() {
            self.mark(self.found[i], if holds { HOLDS } else { FALLING });
        }
        holds
    }

    /// What was found, as an island.
    fn island(&self) -> Island {
        let base = self.matter.base();
        let s = base.config.voxel;
        let unit = s * s * s / if integra_kernel::fault!("matter.island_volume_over_16") { 16.0 } else { FULL as f32 };
        let (mut min, mut max) = ([i32::MAX; 3], [i32::MIN; 3]);
        let mut volume = [0.0f32; MATERIALS];
        let (mut sum, mut weight) = (Vec3::ZERO, 0.0f32);
        let mut voxels = Vec::with_capacity(self.found.len());
        let mut values = Vec::with_capacity(self.found.len());
        for p in &self.found {
            let slot = &self.slots[p.slot as usize];
            let at = p.at as i32;
            let v = [slot.at[0] * BRICK + (at >> 4 & 15), slot.at[1] * BRICK + (at & 15), slot.at[2] * BRICK + (at >> 8)];
            for a in 0..3 {
                min[a] = min[a].min(v[a]);
                max[a] = max[a].max(v[a]);
            }
            let voxel = slot.voxels.as_ref().expect("ground never falls")[p.at as usize];
            voxels.push(v);
            values.push(voxel);
            let f = fill(voxel) as f32;
            volume[material(voxel) as usize] += f * unit;
            let middle =
                Vec3::new((v[0] as f32 + 0.5) * s, (v[1] as f32 + 0.5 * f / FULL as f32) * s, (v[2] as f32 + 0.5) * s);
            sum += middle * f;
            weight += f;
        }
        Island {
            voxels,
            values,
            min,
            max,
            bounds: Aabb { min: corner(base, min), max: corner(base, max.map(|a| a + 1)) },
            volume,
            // Every voxel of it has some fill, so it weighs something.
            center: sum * (1.0 / weight),
        }
    }
}
