//! What changes matter: digging ([`Op::Carve`]), filling ([`Op::Fill`]), taking voxels out
//! ([`Matter::remove`]) and growing back ([`heal`]). Each makes new bricks and pages among the
//! content nodes, and has the world's [`Page`] rows name them.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};

use integra_kernel::content::{self, ContentHash};
use integra_kernel::math::Aabb;
use integra_kernel::{EntityId, World};
use integra_math::hash::Fnv64;

use crate::base::{Base, floor};
use crate::kept::{Listed, listed};
use crate::shape::Shape;
use crate::state::{Head, Matter, Page};
use crate::{BEDROCK, BRICK, BRICK_VOXELS, MATERIALS, fill, index, material, page_of, quantize, voxel};

impl Matter {
    /// Carry out `ops`, in order, on `world`'s matter (read now through `base`): new bricks and
    /// pages are made, the world's [`Page`] rows changed to name them. `tick` is when (healing
    /// waits from it). What came out and went in is returned.
    pub fn apply(world: &mut World, base: &Arc<Base>, ops: &[Op], tick: u64) -> Outcome {
        let matter = Matter::of(world, base.clone());
        let mut change = Change::default();
        for op in ops {
            let key = op.key(base);
            for c in op.bricks(base) {
                let was = match change.bricks.get(&c).filter(|_| !integra_kernel::fault!("matter.ops_read_stale_brick")) {
                    Some(made) => made.name,
                    None => name(&matter, c),
                };
                let done = run(&matter, c, was, key, |voxels, _| op.run(base, c, voxels));
                let now = change.bricks.get(&c).map_or_else(|| name(&matter, c), |made| made.name);
                change.note(c, now, done, tick);
            }
        }
        change.finish(world, &matter)
    }

    /// Remove exactly the voxels `voxels` (voxel coordinates, any order; empty ones and bedrock
    /// are left as they are) from `world`'s matter: what a collapse takes away to drop it
    /// elsewhere ([`crate::settle`]), or a hand takes out of a heap. Like [`Matter::apply`], new
    /// bricks and pages are made and what came out is returned.
    pub fn remove(world: &mut World, base: &Arc<Base>, voxels: &[[i32; 3]], tick: u64) -> Outcome {
        let matter = Matter::of(world, base.clone());
        // Brick after brick, and each brick's voxels as they lie in it.
        let mut places: Vec<([i32; 3], u16)> = Vec::with_capacity(voxels.len());
        for v in voxels.iter().filter(|v| base.extent.contains(**v)) {
            let ([bx, by, bz], [lx, ly, lz]) = (v.map(|a| a.div_euclid(BRICK)), v.map(|a| a.rem_euclid(BRICK)));
            places.push(([bx, by, bz], index(lx, ly, lz) as u16));
        }
        places.sort_unstable();
        places.dedup();
        let mut change = Change::default();
        for brick in places.chunk_by(|a, b| a.0 == b.0) {
            let c = brick[0].0;
            let mut key = Fnv64::default();
            key.write(b"remove");
            key.write_u64(base.fingerprint());
            for (_, i) in brick {
                key.write_u64(u64::from(*i));
            }
            let was = name(&matter, c);
            let done = run(&matter, c, was, key.finish(), |voxels, _| {
                let mut removed = [0u32; MATERIALS];
                for (_, i) in brick {
                    let v = &mut voxels[usize::from(*i)];
                    if fill(*v) > 0 && material(*v) != BEDROCK {
                        removed[material(*v) as usize] += u32::from(fill(*v));
                        *v = 0;
                    }
                }
                (removed, [0; MATERIALS])
            });
            change.note(c, was, done, tick);
        }
        change.finish(world, &matter)
    }
}

/// What brick `c` is named: its node's, or [`ContentHash::NONE`] while it is the base's own.
fn name(matter: &Matter, c: [i32; 3]) -> ContentHash {
    matter.edit(c).map_or(ContentHash::NONE, |e| e.hash)
}

/// What came out and went in (in fills, until [`Change::finish`]), and what each touched brick
/// became, as its page is to list it.
#[derive(Default)]
struct Change {
    total: Outcome,
    bricks: BTreeMap<[i32; 3], Listed>,
}

impl Change {
    /// Brick `c` was `was` and is, from `tick` on, what `done` says.
    fn note(&mut self, c: [i32; 3], was: ContentHash, done: Done, tick: u64) {
        if done.name == was {
            return;
        }
        for m in 0..MATERIALS {
            self.total.removed[m] += done.removed[m] as f32;
            self.total.added[m] += done.added[m] as f32;
        }
        self.bricks.insert(c, Listed { name: done.name, edited: tick });
    }

    /// Write the changed bricks into their pages, and the pages into the world, whose matter was
    /// `matter`; what was done, summed up.
    fn finish(self, world: &mut World, matter: &Matter) -> Outcome {
        let Change { total: mut out, bricks } = self;
        let voxel = matter.base().config.voxel;
        let unit = voxel * voxel * voxel / crate::FULL as f32;
        for m in 0..MATERIALS {
            out.removed[m] *= unit;
            out.added[m] *= unit;
        }
        out.bricks = bricks.len() as u32;
        out.changed = bricks.keys().copied().collect();
        if bricks.is_empty() {
            return out;
        }
        // Page after page, and each page's bricks in their order.
        let mut made: Vec<([i32; 3], Listed)> = bricks.into_iter().collect();
        made.sort_by_key(|(c, _)| page_of(*c));
        for made in made.chunk_by(|a, b| page_of(a.0) == page_of(b.0)) {
            let [x, z] = page_of(made[0].0);
            // Of two rows for one page, the last is it (as it is read).
            let row = world.iter::<Page>().filter(|(_, p)| [p.x, p.z] == [x, z]).last().map(|(e, _)| e);
            let entries = merged(matter.page([x, z]).map_or(&[], |p| &p.bricks), made);
            if entries.is_empty() {
                if let Some(e) = row {
                    world.despawn(e);
                }
                continue;
            }
            let (children, bytes) = listed(&entries);
            let hash = content::put(&children, bytes);
            let e = row.unwrap_or_else(|| world.spawn());
            world.insert(e, Page { x, z, hash, bricks: entries.len() as u32, _pad: 0 });
        }
        if let Some(head) = world.get_mut::<Head>(EntityId::WORLD) {
            head.revision += 1;
            head.changed += made.len() as u64;
        }
        out
    }
}

/// What a page that listed `old` lists once the bricks of `made` are as they say (those that are
/// the base's own again, not at all). Both ascend by coordinate, and so does what comes out.
fn merged(old: &[([i32; 3], crate::Entry)], made: &[([i32; 3], Listed)]) -> Vec<([i32; 3], Listed)> {
    let mut out = Vec::with_capacity(old.len() + made.len());
    let mut made = made.iter().copied().peekable();
    let add = |(c, b): ([i32; 3], Listed), out: &mut Vec<_>| {
        if !b.name.is_none() {
            out.push((c, b));
        }
    };
    for (c, e) in old {
        while let Some(m) = made.next_if(|m| m.0 < *c) {
            add(m, &mut out);
        }
        match made.next_if(|m| m.0 == *c) {
            Some(m) => add(m, &mut out),
            None => out.push((*c, Listed { name: e.hash, edited: e.edited })),
        }
    }
    made.for_each(|m| add(m, &mut out));
    out
}

type Counts = [u32; MATERIALS];
/// An operation on a brick. A shape and healing both depend on where in the world the brick is,
/// even when two edited bricks have identical bytes: its name alone does not say what goes in.
type OpKey = ([i32; 3], ContentHash, u64);

/// What a brick operation made: the brick's name ([`ContentHash::NONE`]: the base's own), and
/// what it took out and put in, in fills by material.
#[derive(Clone, Copy)]
struct Done {
    name: ContentHash,
    removed: Counts,
    added: Counts,
}

/// A bounded second-chance cache. A prediction replay marks an entry used; eviction skips it
/// once. One new brick replaces one cold result instead of clearing thousands of useful ones.
#[derive(Default)]
struct OpMemo {
    entries: BTreeMap<OpKey, (Done, bool)>,
    order: VecDeque<OpKey>,
}

impl OpMemo {
    fn get(&mut self, key: &OpKey) -> Option<Done> {
        let (value, used) = self.entries.get_mut(key)?;
        *used = true;
        Some(*value)
    }

    fn insert(&mut self, key: OpKey, value: Done, capacity: usize) {
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (value, false);
            return;
        }
        while self.entries.len() >= capacity.max(1) {
            let oldest = self.order.pop_front().expect("one queue entry per cached operation");
            let (_, used) = self.entries.get_mut(&oldest).expect("a queued operation");
            if std::mem::take(used) {
                self.order.push_back(oldest);
            } else {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (value, false));
        self.order.push_back(key);
    }
}

/// Brick operations already worked out: what a brick becomes under one, by where it is, its name
/// and the operation's key. A pure function's cache: replays of a predicted tick (a client steps
/// the same carve every frame until the server confirms it) cost a lookup.
static MEMO: LazyLock<Mutex<OpMemo>> = LazyLock::new(|| Mutex::new(OpMemo::default()));
const MEMO_CAPACITY: usize = 8192;

/// What `op` (named `key`) makes of brick `c` while it is named `was`, from what is remembered or
/// by running it: given the voxels to change and the base's brick there.
fn run(
    matter: &Matter, c: [i32; 3], was: ContentHash, key: u64,
    op: impl FnOnce(&mut [u8; BRICK_VOXELS], &[u8; BRICK_VOXELS]) -> (Counts, Counts),
) -> Done {
    let key = (c, was, key);
    let known = MEMO.lock().unwrap_or_else(|p| p.into_inner()).get(&key);
    if let Some(done) = known
        && (done.name.is_none() || content::touch(done.name))
    {
        return done;
    }
    let ground = matter.base().voxels(c);
    let mut voxels = ground;
    if !was.is_none() {
        match matter.edit(c).filter(|e| e.hash == was) {
            Some(e) => voxels.copy_from_slice(&e.voxels),
            None => voxels.copy_from_slice(&content::get(was).expect("a brick made in this change").bytes),
        }
    }
    let (removed, added) = op(&mut voxels, &ground);
    let name = if voxels == ground { ContentHash::NONE } else { content::put(&[], &voxels[..]) };
    let done = Done { name, removed, added };
    MEMO.lock().unwrap_or_else(|p| p.into_inner()).insert(key, done, MEMO_CAPACITY);
    done
}

/// Something done to matter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// Dig out what `shape` covers wherever `strength` beats the matter's resistance. Strength
    /// falls off towards the shape's edge, so harder matter gives way over less of it: a
    /// material of resistance `r` goes within the shape shrunk to `1 - r / strength` of its size.
    Carve { shape: Shape, strength: f32 },
    /// Fill what `shape` covers with `material` where it is empty (a heap, a wall of earth).
    Fill { shape: Shape, material: u8 },
}

impl Op {
    fn key(&self, base: &Base) -> u64 {
        let mut h = Fnv64::default();
        h.write_u64(base.fingerprint());
        match *self {
            Op::Carve { shape, strength } => {
                h.write(&[1]);
                shape.hash_into(&mut h);
                h.write_f32(strength);
            }
            Op::Fill { shape, material } => {
                h.write(&[2, material]);
                shape.hash_into(&mut h);
            }
        }
        h.finish()
    }

    fn shape(&self) -> Shape {
        match *self {
            Op::Carve { shape, .. } | Op::Fill { shape, .. } => shape,
        }
    }

    /// The bricks it may touch, within the base's extent, ascending.
    fn bricks(&self, base: &Base) -> Vec<[i32; 3]> {
        let s = base.config.voxel;
        let b = self.shape().bounds();
        let e = base.extent;
        let lo = |v: f32, a: usize| floor(v / s).max(e.min[a]).div_euclid(BRICK);
        let hi = |v: f32, a: usize| floor(v / s).min(e.max[a] - 1).div_euclid(BRICK);
        let mut out = Vec::new();
        for bx in lo(b.min.x, 0)..=hi(b.max.x, 0) {
            for by in lo(b.min.y, 1)..=hi(b.max.y, 1) {
                for bz in lo(b.min.z, 2)..=hi(b.max.z, 2) {
                    out.push([bx, by, bz]);
                }
            }
        }
        out
    }

    fn run(&self, base: &Base, c: [i32; 3], voxels: &mut [u8]) -> (Counts, Counts) {
        match *self {
            Op::Carve { shape, strength } => (carve(base, c, voxels, &shape, strength), [0; MATERIALS]),
            Op::Fill { shape, material } => ([0; MATERIALS], fill_shape(base, c, voxels, &shape, material)),
        }
    }
}

/// What [`Matter::apply`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Cubic metres dug out, by material.
    pub removed: [f32; MATERIALS],
    /// Cubic metres filled in, by material.
    pub added: [f32; MATERIALS],
    /// How many bricks changed.
    pub bricks: u32,
    /// Which.
    pub changed: Vec<[i32; 3]>,
}

impl Outcome {
    /// Everything dug out, cubic metres.
    pub fn removed_total(&self) -> f32 {
        self.removed.iter().sum()
    }
}

/// The middle of voxel column `(i, k)`.
fn column_middle(base: &Base, i: i32, k: i32) -> (f32, f32) {
    let s = base.config.voxel;
    ((i as f32 + 0.5) * s, (k as f32 + 0.5) * s)
}

fn carve(base: &Base, c: [i32; 3], voxels: &mut [u8], shape: &Shape, strength: f32) -> Counts {
    let s = base.config.voxel;
    let mut removed = [0u32; MATERIALS];
    let materials = &base.config.materials;
    for lz in 0..BRICK {
        for lx in 0..BRICK {
            let (x, z) = column_middle(base, c[0] * BRICK + lx, c[2] * BRICK + lz);
            // Each material's interval on this column, once.
            let mut intervals: [Option<Option<(f32, f32)>>; MATERIALS] = [None; MATERIALS];
            for ly in 0..BRICK {
                let at = index(lx, ly, lz);
                let v = voxels[at];
                let f = fill(v);
                if f == 0 {
                    continue;
                }
                let m = material(v);
                let resistance = materials.get(m as usize).map_or(f32::INFINITY, |k| k.resistance);
                if m == BEDROCK || !(strength > resistance) {
                    continue;
                }
                let interval = *intervals[m as usize]
                    .get_or_insert_with(|| shape.interval(x, z, 1.0 - resistance / strength));
                let Some((low, high)) = interval else { continue };
                let y0 = (c[1] * BRICK + ly) as f32 * s;
                let top = y0 + f as f32 * s / crate::FULL as f32;
                if high <= y0 || low >= top {
                    continue;
                }
                // A voxel is filled from its bottom, so only what is left under the carve can stay
                // as it is. What is left over it (a cut from below, or through the middle) would
                // float, and is not shifted down: the voxel keeps its bottom part when that loses
                // less than the carve takes, and is left whole otherwise. A tunnel's roof lands on
                // the nearest voxel boundary; a dug floor stays as smooth as it was.
                let below = if low > y0 { low - y0 } else { 0.0 };
                let over = if high < top { top - high } else { 0.0 };
                let taken = (top - y0) - below - over;
                let left = if over <= 0.0 || over <= taken { quantize(below / s) } else { f };
                let left = if left > f { f } else { left };
                removed[m as usize] += (f - left) as u32;
                voxels[at] = voxel(m, left);
            }
        }
    }
    removed
}

fn fill_shape(base: &Base, c: [i32; 3], voxels: &mut [u8], shape: &Shape, with: u8) -> Counts {
    let s = base.config.voxel;
    let mut added = [0u32; MATERIALS];
    for lz in 0..BRICK {
        for lx in 0..BRICK {
            let (x, z) = column_middle(base, c[0] * BRICK + lx, c[2] * BRICK + lz);
            let Some((low, high)) = shape.interval(x, z, 1.0) else { continue };
            for ly in 0..BRICK {
                let y0 = (c[1] * BRICK + ly) as f32 * s;
                if high <= y0 || low >= y0 + s {
                    continue;
                }
                let at = index(lx, ly, lz);
                let v = voxels[at];
                let f = fill(v);
                let solid = f as f32 * s / crate::FULL as f32;
                let start = if low > y0 { low - y0 } else { 0.0 };
                let end = if high < y0 + s { high - y0 } else { s };
                // Matter only grows up from what holds it: the voxel's own solid part, or its floor.
                if start > solid + 1e-4 && start >= s * 0.5 {
                    continue;
                }
                let target = quantize(end / s);
                if target <= f {
                    continue;
                }
                let m = if f > 0 && !integra_kernel::fault!("matter.top_up_recolours") { material(v) } else { with };
                added[with as usize] += (target - f) as u32;
                voxels[at] = voxel(m, target);
            }
        }
    }
    added
}

/// One step of a brick growing back towards `ground` (its base): each voxel's fill moves `step`
/// towards the base's, and takes the base's material wherever the base has any.
fn heal_brick(voxels: &mut [u8], ground: &[u8], step: u8) {
    for (v, &g) in voxels.iter_mut().zip(ground) {
        if *v == g {
            continue;
        }
        let (f, gf) = (fill(*v), fill(g));
        let nf = if f < gf {
            if gf - f > step { f + step } else { gf }
        } else if f > gf {
            if f - gf > step { f - step } else { gf }
        } else {
            f
        };
        let m = if gf > 0 { material(g) } else { material(*v) };
        *v = voxel(m, nf);
    }
}

/// Pack a brick coordinate into a `u64` (21 bits each, offset): ascending as coordinates do.
pub fn pack(c: [i32; 3]) -> u64 {
    let o = |v: i32| (i64::from(v) + (1 << 20)) as u64 & 0x1f_ffff;
    (o(c[0]) << 42) | (o(c[1]) << 21) | o(c[2])
}

/// The brick coordinate [`pack`] packed.
fn unpack(p: u64) -> [i32; 3] {
    let o = |v: u64| (v & 0x1f_ffff) as i32 - (1 << 20);
    [o(p >> 42), o(p >> 21), o(p)]
}

/// One healing pass over `world`'s matter: up to `budget` bricks last dug or filled at least
/// `after` ticks before `tick`, page after page and each page's in coordinate order, from where
/// the last pass stopped, each take a step of `step` back towards the base (and are dropped once
/// they are the base again). A brick `occupied` says a body is in is left for a later pass.
/// Returns the bricks it worked on. Call it every so often (the config's `every_secs`); healing
/// is as deterministic as digging.
pub fn heal(
    world: &mut World,
    base: &Arc<Base>,
    tick: u64,
    after: u64,
    step: u8,
    budget: usize,
    occupied: impl Fn(&Aabb) -> bool,
) -> Vec<[i32; 3]> {
    let matter = Matter::of(world, base.clone());
    let due: Vec<([i32; 3], ContentHash, u64)> = matter
        .edited()
        .filter(|(_, e)| tick.saturating_sub(e.edited) >= after)
        .map(|(c, e)| (c, e.hash, e.edited))
        .collect();
    if due.is_empty() {
        return Vec::new();
    }
    let mut cursor = world.get::<Head>(EntityId::WORLD).map_or(0, |h| h.heal_cursor);
    let last = unpack(cursor);
    let start = due.partition_point(|(c, ..)| (page_of(*c), *c) <= (page_of(last), last)) % due.len();
    let mut key = Fnv64::default();
    key.write(b"heal");
    key.write(&[step]);
    key.write_u64(base.fingerprint());
    let key = key.finish();
    let mut change = Change::default();
    for n in 0..due.len().min(budget) {
        let (c, was, edited) = due[(start + n) % due.len()];
        cursor = pack(c);
        if occupied(&base.brick_bounds(c)) {
            continue;
        }
        let done = run(&matter, c, was, key, |voxels, ground| {
            heal_brick(voxels, ground, step);
            ([0; MATERIALS], [0; MATERIALS])
        });
        // Healing's own changes leave the brick as long dug as it was.
        change.bricks.insert(c, Listed { name: done.name, edited });
    }
    if let Some(head) = world.get_mut::<Head>(EntityId::WORLD) {
        head.heal_cursor = cursor;
    }
    change.finish(world, &matter).changed
}
