//! Deterministic spatial queries over plain geometry. No game components or visibility policy.
//!
//! Solids that stand ([`HullIndex`]: hulls, lines through them, what a region reaches), boxes
//! that move ([`BodyIndex`]: what a region, a radius or a swept box reaches, kept as they move),
//! creatures of a few parts ([`Compound`]: who stands in one and the way out, what strikes it)
//! and planar candidate buckets ([`Grid`]). Every query answers in a fixed order (ascending
//! slots or insertion order), the same on every target.
use integra_kernel::math::{Aabb, Vec3};
use std::collections::BTreeMap;
use std::mem::MaybeUninit;

mod bodies;
pub mod compound;
pub mod history;
pub mod hull;
pub mod reach;
pub mod sight;
mod slabs;

use slabs::{Bounds4, Slabs};

pub use bodies::BodyIndex;
pub use compound::{Compound, Extent, Frame, Part, Upright};
pub use history::History;
pub use hull::{Contact, Face, Hull, Plane, Probe};
pub use reach::{Band, Candidate, Occluder, Open, Reach, Side, Targets};
pub use sight::Sightlines;

/// A straight line from one point to another as the clear-line tests take it: set up once, then
/// asked of any number of hulls ([`Segment::crosses`], [`Segment::clear_of`], [`HullIndex::clear`]).
/// Every line through solids (sight, a blow's reach, a climber's way round a corner) is this one
/// test; two rules, each the caller's to choose, say what counts:
///
/// - **Its ends** (`margin`, metres): what it passes through within `margin` of either end does
///   not count, so an eye or a target touching a surface is not behind it. A segment no longer
///   than its two margins passes through nothing.
/// - **Grazing** (`graze`, metres): a hull it passes through for less than `graze` of its length
///   it only grazes (it touches an edge or a corner, or clips it by a hair), and that does not
///   count either. At 0 every crossing counts, even one that only touches an edge.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    from: Vec3,
    to: Vec3,
    /// From `from` towards `to`, unit length (zero when `empty`).
    dir: Vec3,
    /// What counts lies between these distances from `from` along `dir`.
    start: f32,
    end: f32,
    graze: f32,
    /// Its box, grown so that rounding never leaves out a hull it crosses: a hull whose box does
    /// not overlap it is passed without its exact test.
    reach: Aabb,
    /// No longer than its two margins: it crosses nothing.
    empty: bool,
}

impl Segment {
    /// The line from `from` to `to`, its ends' `margin` and its `graze` not counting (see the
    /// type's docs).
    pub fn new(from: Vec3, to: Vec3, margin: f32, graze: f32) -> Segment {
        let delta = to - from;
        let length = delta.length();
        let empty = length <= 2.0 * margin.max(0.0);
        let dir = if empty { Vec3::ZERO } else { delta * (1.0 / length) };
        // Rounding moves where a point of the line is computed by a few units in the last place
        // of its largest coordinate: the box is grown by many times that.
        let far = [from.x, from.y, from.z, to.x, to.y, to.z].into_iter().fold(0.0f32, |m, c| m.max(c.abs()));
        let pad = Vec3::ONE * (1e-4 + far * 1e-6);
        let reach = Aabb { min: from.min(to) - pad, max: from.max(to) + pad };
        Segment { from, to, dir, start: margin, end: length - margin, graze: graze.max(0.0), reach, empty }
    }

    /// Where it starts.
    pub fn from(&self) -> Vec3 {
        self.from
    }

    /// Where it ends.
    pub fn to(&self) -> Vec3 {
        self.to
    }

    /// Its box, grown so that rounding never leaves out a hull it crosses: no hull whose box does
    /// not overlap it is ever crossed, so an index asked for what overlaps it misses nothing.
    pub fn reach(&self) -> Aabb {
        self.reach
    }

    /// Whether it passes through `hull`, as its ends and grazing say.
    pub fn crosses(&self, hull: &Hull) -> bool {
        if self.empty || !hull.bounds.overlaps(&self.reach) {
            return false;
        }
        let interval = if hull.is_box() { hull.bounds.ray(self.from, self.dir) } else { hull.ray(self.from, self.dir) };
        interval.is_some_and(|(enter, exit)| enter < self.end && exit > self.start && exit - enter >= self.graze)
    }

    /// Whether it passes through none of `hulls` (each tested: [`HullIndex::clear`] asks an index).
    pub fn clear_of<'a>(&self, hulls: impl IntoIterator<Item = &'a Hull>) -> bool {
        !hulls.into_iter().any(|h| self.crosses(h))
    }
}

/// Immutable hull hierarchy: boxes and cut solids share the same broad phase, with exact
/// intersection tests at the leaves. Only an index: every query answers exactly what testing
/// every hull in turn would (`clear` as [`Segment::crosses`] of each hull, `overlapping` as each
/// box's `overlaps`), whatever the tree's shape. (Of hulls that are solids: an inside-out box, or one
/// with no number for a side, is in no order a tree could keep.)
///
/// Built by binned surface-area heuristic (no more than [`HullIndex::BINS`] candidate splits per
/// axis, leaves of up to [`HullIndex::LEAF`] hulls, median splits past [`HullIndex::DEEP`] levels
/// so a traversal's stack is bounded), then collapsed into four-child nodes. SIMD tests four
/// child boxes together; octant-specific orders visit nearer children first without sorting
/// during traversal. Node intervals are padded so rounding cannot cull an exact leaf hit.
pub struct HullIndex {
    blocks: Vec<Hull>,
    /// Where each of `blocks` was in the list the index was built from.
    order: Vec<u32>,
    nodes: Vec<WideNode>,
}

struct Builder {
    blocks: Vec<Hull>,
    order: Vec<u32>,
    nodes: Vec<Node>,
}

/// Construction scratch: a leaf lists `count` hulls from `first`; an inner node's children
/// are the next node and node `first` (`count == 0`). Discarded after conversion to wide nodes.
struct Node {
    bounds: Aabb,
    first: u32,
    count: u32,
}

/// At most three pending siblings per level: DEEP heuristic levels, then at most 30 median
/// levels for the u32-indexed hulls with four per leaf. 3 * (32 + 30) + 1 fits in this stack.
const STACK: usize = 192;

/// Four child bounds in structure-of-arrays order: a SIMD lane is one child, not one axis.
struct WideNode {
    bounds: Bounds4,
    child: [Child; 4],
    /// Far-to-near child order for each direction octant, packed as four two-bit indices.
    order: [u8; 8],
    valid: u8,
}

#[derive(Clone, Copy, Default)]
struct Child {
    first: u32,
    count: u32,
}

impl HullIndex {
    /// Most hulls in a leaf.
    pub const LEAF: usize = 4;
    /// Candidate split planes per axis.
    pub const BINS: usize = 12;
    /// Levels split by the heuristic; deeper ones split at the median (depth stays logarithmic).
    pub const DEEP: usize = 32;

    pub fn new(blocks: Vec<Hull>) -> Self {
        let order = (0..blocks.len() as u32).collect();
        let mut builder = Builder { blocks, order, nodes: Vec::new() };
        let mut nodes = Vec::new();
        if !builder.blocks.is_empty() {
            builder.nodes.reserve(2 * builder.blocks.len() / Self::LEAF + 1);
            builder.build(0, builder.blocks.len(), 0);
            Self::collapse(&builder.nodes, 0, &mut nodes);
        }
        Self { blocks: builder.blocks, order: builder.order, nodes }
    }

    // Wald et al. (2008), multi-branching BVHs: replace the largest-area inner child by its
    // children until the SIMD node is full. The binary SAH tree is construction scratch only.
    fn collapse(binary: &[Node], root: usize, out: &mut Vec<WideNode>) -> u32 {
        let index = out.len() as u32;
        let mut frontier = [root; 4];
        let mut len = 1;
        while len < 4 {
            let expand = (0..len)
                .filter(|&k| binary[frontier[k]].count == 0)
                .max_by(|&a, &b| area(&binary[frontier[a]].bounds).total_cmp(&area(&binary[frontier[b]].bounds)));
            let Some(k) = expand else { break };
            let parent = frontier[k];
            frontier[k] = parent + 1;
            frontier[len] = binary[parent].first as usize;
            len += 1;
        }
        let boxes = std::array::from_fn(|k| binary[frontier[k]].bounds);
        let bounds = Bounds4::new(boxes);
        let order = std::array::from_fn(|octant| {
            let mut lanes = [0usize, 1, 2, 3];
            let score = |k: usize| {
                let c = boxes[k].center();
                (if octant & 1 == 0 { c.x } else { -c.x })
                    + (if octant & 2 == 0 { c.y } else { -c.y })
                    + (if octant & 4 == 0 { c.z } else { -c.z })
            };
            lanes[..len].sort_unstable_by(|&a, &b| score(b).total_cmp(&score(a)).then(a.cmp(&b)));
            lanes.into_iter().enumerate().fold(0u8, |packed, (k, lane)| packed | ((lane as u8) << (k * 2)))
        });
        out.push(WideNode { bounds, child: [Child::default(); 4], order, valid: (1 << len) - 1 });
        for k in 0..len {
            let node = &binary[frontier[k]];
            let first = if node.count == 0 { Self::collapse(binary, frontier[k], out) } else { node.first };
            out[index as usize].child[k] = Child { first, count: node.count };
        }
        index
    }

    /// No hulls.
    pub fn empty() -> Self {
        Self { blocks: Vec::new(), order: Vec::new(), nodes: Vec::new() }
    }

    /// How many hulls it holds.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Whether `line` passes through none of the hulls ([`Segment::crosses`]).
    pub fn clear(&self, line: &Segment) -> bool {
        self.nodes.is_empty()
            || line.empty
            || if self.blocks.len() <= Self::LEAF { line.clear_of(&self.blocks) } else { !self.hit(line) }
    }

    /// Whether `line` passes through any hull, as each hull's exact test says.
    fn hit(&self, line: &Segment) -> bool {
        let slabs = Slabs::new(line.from, line.dir, line.start, line.end);
        let screen = slabs.screens();
        let octant =
            (line.dir.x < 0.0) as usize | (((line.dir.y < 0.0) as usize) << 1) | (((line.dir.z < 0.0) as usize) << 2);
        // Entries below `top` are written before they are read: no 1.5 KB clear per query.
        let mut stack = [const { MaybeUninit::<Child>::uninit() }; STACK];
        stack[0].write(Child { first: 0, count: 0 });
        let mut top = 1usize;
        while top > 0 {
            top -= 1;
            // SAFETY: every entry below `top` was written by the push that raised `top` past it.
            let child = unsafe { stack[top].assume_init() };
            if child.count > 0 {
                let leaf = &self.blocks[child.first as usize..(child.first + child.count) as usize];
                // A box hull the line crosses has its exact interval within the line, which the
                // node test never culls: screening its box first spares most of a long line's
                // leaf hulls their exact interval, and changes no answer.
                let crossed = if screen {
                    leaf.iter().any(|h| (!h.is_box() || slabs.crosses(&h.bounds)) && line.crosses(h))
                } else {
                    leaf.iter().any(|h| line.crosses(h))
                };
                if crossed {
                    return true;
                }
                continue;
            }
            let node = &self.nodes[child.first as usize];
            let mask = slabs.mask(&node.bounds, node.valid);
            if mask == 0 {
                continue;
            }
            let mut order = node.order[octant];
            for _ in 0..4 {
                let lane = (order & 3) as usize;
                order >>= 2;
                if mask & (1 << lane) != 0 {
                    stack[top].write(node.child[lane]);
                    top += 1;
                }
            }
        }
        false
    }

    /// Every hull whose box overlaps `region` (`Aabb::overlaps`), by its index in the list the
    /// index was built from, ascending, appended to `out`.
    pub fn overlapping(&self, region: &Aabb, out: &mut Vec<u32>) {
        if self.nodes.is_empty() {
            return;
        }
        let from = out.len();
        let mut stack = [Child::default(); STACK];
        stack[0] = Child { first: 0, count: 0 };
        let mut top = 1usize;
        while top > 0 {
            top -= 1;
            let child = stack[top];
            if child.count > 0 {
                let range = child.first as usize..(child.first + child.count) as usize;
                for (h, &o) in self.blocks[range.clone()].iter().zip(&self.order[range]) {
                    if h.bounds.overlaps(region) {
                        out.push(o);
                    }
                }
                continue;
            }
            let node = &self.nodes[child.first as usize];
            let mut mask = node.bounds.overlapping(region) & node.valid;
            while mask != 0 {
                let lane = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                stack[top] = node.child[lane];
                top += 1;
            }
        }
        out[from..].sort_unstable();
    }
}

impl Builder {
    fn bounds_of(&self, start: usize, end: usize) -> (Aabb, Aabb) {
        let first = &self.blocks[start].bounds;
        let (mut bounds, mut centres) = (*first, Aabb { min: first.center(), max: first.center() });
        for b in &self.blocks[start + 1..end] {
            bounds.min = bounds.min.min(b.bounds.min);
            bounds.max = bounds.max.max(b.bounds.max);
            let c = b.bounds.center();
            centres.min = centres.min.min(c);
            centres.max = centres.max.max(c);
        }
        (bounds, centres)
    }

    fn build(&mut self, start: usize, end: usize, depth: usize) {
        let (bounds, centres) = self.bounds_of(start, end);
        let index = self.nodes.len();
        self.nodes.push(Node { bounds, first: start as u32, count: (end - start) as u32 });
        let n = end - start;
        if n <= HullIndex::LEAF {
            return;
        }
        let extent = centres.max - centres.min;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        let (lo, span) = (centres.min.axis(axis), extent.axis(axis));
        let mid = if span <= 0.0 || depth >= HullIndex::DEEP {
            None
        } else {
            self.sah_split(start, end, &bounds, axis, lo, span)
        };
        let mid = mid.unwrap_or_else(|| {
            let mid = (start + end) / 2;
            self.select(start, end, mid, axis);
            mid
        });
        self.nodes[index].count = 0;
        self.build(start, mid, depth + 1);
        let right = self.nodes.len() as u32;
        self.nodes[index].first = right;
        self.build(mid, end, depth + 1);
    }

    /// Order `start..end` so that `mid` splits it at the median of centres along `axis`.
    fn select(&mut self, start: usize, end: usize, mid: usize, axis: usize) {
        let mut items: Vec<(Hull, u32)> =
            self.blocks[start..end].iter().copied().zip(self.order[start..end].iter().copied()).collect();
        items.select_nth_unstable_by(mid - start, |a, b| {
            a.0.bounds.center().axis(axis).total_cmp(&b.0.bounds.center().axis(axis)).then(a.1.cmp(&b.1))
        });
        for (k, (h, o)) in items.into_iter().enumerate() {
            self.blocks[start + k] = h;
            self.order[start + k] = o;
        }
    }

    /// The cheapest split of `start..end` along `axis` by the surface-area heuristic over
    /// [`HullIndex::BINS`] bins of centres, partitioned in place; `None` when a leaf is cheaper
    /// (and allowed) or every split leaves one side empty.
    fn sah_split(&mut self, start: usize, end: usize, whole: &Aabb, axis: usize, lo: f32, span: f32) -> Option<usize> {
        const B: usize = HullIndex::BINS;
        let bin = |h: &Hull| -> usize {
            let k = ((h.bounds.center().axis(axis) - lo) / span * B as f32) as usize;
            k.min(B - 1)
        };
        let mut counts = [0usize; B];
        let mut boxes = [None::<Aabb>; B];
        for h in &self.blocks[start..end] {
            let k = bin(h);
            counts[k] += 1;
            boxes[k] = Some(boxes[k].map_or(h.bounds, |b| union(&b, &h.bounds)));
        }
        // Areas of everything left of each plane and right of it.
        let mut left = [(0usize, 0.0f32); B];
        let mut acc: Option<Aabb> = None;
        let mut count = 0;
        for k in 0..B - 1 {
            count += counts[k];
            if let Some(b) = boxes[k] {
                acc = Some(acc.map_or(b, |a| union(&a, &b)));
            }
            left[k] = (count, acc.map_or(0.0, |a| area(&a)));
        }
        let mut best: Option<(f32, usize)> = None;
        let (mut acc, mut count) = (None::<Aabb>, 0usize);
        for k in (1..B).rev() {
            count += counts[k];
            if let Some(b) = boxes[k] {
                acc = Some(acc.map_or(b, |a| union(&a, &b)));
            }
            let (lc, la) = left[k - 1];
            if lc == 0 || count == 0 {
                continue;
            }
            let cost = lc as f32 * la + count as f32 * acc.map_or(0.0, |a| area(&a));
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((cost, k));
            }
        }
        let (cost, plane) = best?;
        let n = end - start;
        // A node costs about one more box test per hull than a leaf's hulls do.
        if n <= HullIndex::LEAF * 4 && cost >= area(whole) * (n as f32 - 1.0) {
            return None;
        }
        // Partition in place: hulls in bins below `plane` first.
        let (mut lo, mut hi) = (start, end);
        while lo < hi {
            if bin(&self.blocks[lo]) < plane {
                lo += 1;
            } else {
                hi -= 1;
                self.blocks.swap(lo, hi);
                self.order.swap(lo, hi);
            }
        }
        Some(lo)
    }
}

fn union(a: &Aabb, b: &Aabb) -> Aabb {
    Aabb { min: a.min.min(b.min), max: a.max.max(b.max) }
}

fn area(b: &Aabb) -> f32 {
    let d = b.max - b.min;
    d.x * d.y + d.y * d.z + d.z * d.x
}

/// First contact fraction of a moving box with another box moving by `other_motion`.
/// The fraction is within this step, 0..=1; an initial overlap returns zero.
#[inline]
pub fn sweep(from: Vec3, to: Vec3, half: Vec3, bounds: &Aabb, other_motion: Vec3) -> Option<f32> {
    let grown = Aabb { min: bounds.min - half, max: bounds.max + half };
    grown.ray_step(from, (to - from) - other_motion)
}

/// Contact point on a box and its outward face normal, for a box moving along a segment.
#[inline]
pub fn entry_face(b: &Aabb, from: Vec3, to: Vec3, half: Vec3) -> Option<(Vec3, Vec3)> {
    let grown = Aabb { min: b.min - half, max: b.max + half };
    let dir = to - from;
    if dir == Vec3::ZERO {
        return None;
    }
    if step_outside(&grown, from, dir) {
        return None;
    }
    let t = grown.ray_step(from, dir)?;
    let centre = from + dir * t;
    // Face selection uses f32 plane times even though the hit interval uses f64. The
    // comparisons below keep the first axis on a tie and ignore parallel and NaN lanes.
    let min = grown.min.into_array();
    let max = grown.max.into_array();
    let origin = from.into_array();
    let direction = dir.into_array();
    let [x, y, z] = std::array::from_fn(|axis| {
        let d = direction[axis];
        let plane = if d > 0.0 { min[axis] } else { max[axis] };
        let time = (plane - origin[axis]) / d;
        if d == 0.0 { f32::NEG_INFINITY } else { time.max(f32::NEG_INFINITY) }
    });
    let axis = if z > x.max(y) { 2 } else { usize::from(y > x) };
    let mut normal = Vec3::ZERO;
    normal.set_axis(axis, if direction[axis] > 0.0 { -1.0 } else { 1.0 });
    // On the box itself: the shot's centre less its half size along the normal.
    let at = b.closest_point(centre - normal * half.axis(axis));
    Some((at, normal))
}

// Extend the step to twice its length. Strict comparisons against representable
// planes are conservative even when the extended end rounds. Test both endpoints
// in each slab so reversed bounds still follow the precise interval's rules.
#[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline]
fn step_outside(bounds: &Aabb, from: Vec3, dir: Vec3) -> bool {
    let outside = |origin: f32, d: f32, min: f32, max: f32| {
        let extended = origin + 2.0 * d;
        let lo = origin.min(extended);
        let hi = origin.max(extended);
        d.is_finite() & (((lo > min) & (lo > max)) | ((hi < min) & (hi < max)))
    };
    outside(from.x, dir.x, bounds.min.x, bounds.max.x)
        | outside(from.y, dir.y, bounds.min.y, bounds.max.y)
        | outside(from.z, dir.z, bounds.min.z, bounds.max.z)
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn step_outside(bounds: &Aabb, from: Vec3, dir: Vec3) -> bool {
    use core::arch::wasm32::*;
    let pack = |v: Vec3| f32x4(v.x, v.y, v.z, 0.0);
    let origin = pack(from);
    let d = pack(dir);
    let min = pack(bounds.min);
    let max = pack(bounds.max);
    let extended = f32x4_add(origin, f32x4_add(d, d));
    // A finite displacement from the original subtraction requires a finite origin.
    // On these lanes `extended` can overflow to infinity but cannot be NaN.
    let lo = f32x4_pmin(origin, extended);
    let hi = f32x4_pmax(origin, extended);
    let above = v128_and(f32x4_gt(lo, min), f32x4_gt(lo, max));
    let below = v128_and(f32x4_lt(hi, min), f32x4_lt(hi, max));
    let finite = f32x4_lt(f32x4_abs(d), f32x4_splat(f32::INFINITY));
    i32x4_bitmask(v128_and(v128_or(above, below), finite)) & 0b111 != 0
}

/// Whether a vertical cylinder overlaps a box. Touching faces do not overlap.
/// Inlined, so a caller in another crate makes no call. The footprint clamp is `f32::clamp`
/// without its `min <= max` assertion, with the point as the first operand: one `maxss` and one
/// `minss` per axis that read the bounds straight from memory on x86. The same answer as
/// `clamp` wherever `clamp` would not panic, and a defined one for reversed or NaN bounds.
#[inline]
pub fn cylinder_overlaps(b: &Aabb, x: f32, z: f32, radius: f32, bottom: f32, top: f32) -> bool {
    if top <= b.min.y || bottom >= b.max.y {
        return false;
    }
    // A NaN `p` clamps to `lo` here (where `clamp` keeps it), but `lo - p` is NaN either way,
    // so the test below fails just the same.
    let clamp = |p: f32, lo: f32, hi: f32| {
        let p = if p > lo { p } else { lo };
        if p < hi { p } else { hi }
    };
    let (dx, dz) = (clamp(x, b.min.x, b.max.x) - x, clamp(z, b.min.z, b.max.z) - z);
    dx * dx + dz * dz < radius * radius
}

/// Where the ray `from + t·dir` first enters an upright cylinder of `radius` and `height` standing
/// at `base` (its foot's centre), `t` not negative: `t` and the outward normal there (out of its
/// round side, its top or its foot). `None` if it misses, or starts inside it (it passes out of
/// one it starts in).
pub fn ray_cylinder(from: Vec3, dir: Vec3, base: Vec3, radius: f32, height: f32) -> Option<(f32, Vec3)> {
    let (ox, oz) = (from.x - base.x, from.z - base.z);
    let (y0, y1) = (base.y, base.y + height);
    let inside_round = ox * ox + oz * oz <= radius * radius;
    if inside_round && from.y >= y0 && from.y <= y1 {
        return None;
    }
    let a = dir.x * dir.x + dir.z * dir.z;
    // Through its round side.
    let side = (a > 1e-8)
        .then(|| {
            let b = ox * dir.x + oz * dir.z;
            let disc = b * b - a * (ox * ox + oz * oz - radius * radius);
            (disc >= 0.0).then(|| (-b - disc.sqrt()) / a)
        })
        .flatten()
        .filter(|&t| t >= 0.0 && (y0..=y1).contains(&(from.y + dir.y * t)))
        .map(|t| {
            let p = from + dir * t;
            (t, Vec3::new(p.x - base.x, 0.0, p.z - base.z).normalize_or_zero())
        });
    // Through its top (or its foot, from under it).
    let cap = (dir.y.abs() > 1e-6)
        .then(|| if dir.y < 0.0 { (y1, Vec3::UP) } else { (y0, -Vec3::UP) })
        .map(|(y, normal)| ((y - from.y) / dir.y, normal))
        .filter(|&(t, _)| {
            let p = from + dir * t;
            let (px, pz) = (p.x - base.x, p.z - base.z);
            t >= 0.0 && px * px + pz * pz <= radius * radius
        });
    match (side, cap) {
        (Some(s), Some(c)) => Some(if s.0 <= c.0 { s } else { c }),
        (s, c) => s.or(c),
    }
}

/// A planar grid of buckets, for conservative candidates: what was put in the cells a query
/// reaches. The caller performs its exact test. Points are `[x, z]` on the ground (or any plane's
/// two coordinates); a value put in by its box is in every cell the box touches. Sparse, so it
/// holds anything anywhere at the cost of the cells that hold something, and ordered (no hashing),
/// so every query answers in the same order on every target.
pub struct Grid<T> {
    cell: f32,
    entries: BTreeMap<(i32, i32), Vec<T>>,
}

impl<T> Grid<T> {
    /// An empty grid of square cells `cell` wide.
    pub fn new(cell: f32) -> Self {
        assert!(cell.is_finite() && cell > 0.0, "cell size must be finite and positive");
        Self { cell, entries: BTreeMap::new() }
    }

    fn cell_of(&self, p: [f32; 2]) -> (i32, i32) {
        ((p[0] / self.cell).floor() as i32, (p[1] / self.cell).floor() as i32)
    }

    /// Put `value` in the cell `at` is in.
    pub fn insert(&mut self, at: [f32; 2], value: T) {
        self.entries.entry(self.cell_of(at)).or_default().push(value);
    }

    /// Put `value` in every cell the box from `lo` to `hi` (its lowest and highest corners)
    /// touches.
    pub fn insert_box(&mut self, lo: [f32; 2], hi: [f32; 2], value: T)
    where
        T: Clone,
    {
        let ((x0, z0), (x1, z1)) = (self.cell_of(lo), self.cell_of(hi));
        for x in x0..=x1 - i32::from(integra_kernel::fault!("spatial.grid_box_misses_last_column") && x1 > x0) {
            for z in z0..=z1 {
                self.entries.entry((x, z)).or_default().push(value.clone());
            }
        }
    }

    /// What lies in the cells from `lo` to `hi` (cell coordinates, inclusive), in stable cell
    /// and insertion order.
    fn reached(&self, lo: (i32, i32), hi: (i32, i32)) -> impl Iterator<Item = &T> {
        (lo.0..=hi.0).flat_map(move |cx| (lo.1..=hi.1).filter_map(move |cz| self.entries.get(&(cx, cz))).flatten())
    }

    /// Candidates in cells within `radius` of `at`'s, in stable cell and insertion order (a value
    /// put in by its box, once for each of its cells reached).
    pub fn candidates(&self, at: [f32; 2], radius: f32) -> impl Iterator<Item = &T> {
        let (lo, hi) = self.span(at, radius);
        self.reached(lo, hi)
    }

    /// Whether what was put in at the point `p` is among the [candidates](Grid::candidates)
    /// within `radius` of `at`: the same cells, asked of one point instead of gathered.
    pub fn reaches(&self, at: [f32; 2], radius: f32, p: [f32; 2]) -> bool {
        let (lo, hi) = self.span(at, radius);
        let (x, z) = self.cell_of(p);
        (lo.0..=hi.0).contains(&x) && (lo.1..=hi.1).contains(&z)
    }

    /// The cells within `radius` of `at`'s: the lowest and the highest, inclusive.
    fn span(&self, at: [f32; 2], radius: f32) -> ((i32, i32), (i32, i32)) {
        let (x, z) = self.cell_of(at);
        let reach = (radius.max(0.0) / self.cell).ceil() as i32;
        ((x.saturating_sub(reach), z.saturating_sub(reach)), (x.saturating_add(reach), z.saturating_add(reach)))
    }

    /// Everything in the cells the box from `lo` to `hi` touches and `pad` more cells each way,
    /// each once: ordered by `key` and kept once per key (a value put in by its box is in many
    /// cells).
    pub fn gathered<K: Ord>(&self, lo: [f32; 2], hi: [f32; 2], pad: i32, key: impl Fn(&T) -> K) -> Vec<T>
    where
        T: Clone,
    {
        let ((x0, z0), (x1, z1)) = (self.cell_of(lo), self.cell_of(hi));
        let lo = (x0.saturating_sub(pad), z0.saturating_sub(pad));
        let hi = (x1.saturating_add(pad), z1.saturating_add(pad));
        let mut found: Vec<T> = self.reached(lo, hi).cloned().collect();
        found.sort_by_key(|v| key(v));
        found.dedup_by(|a, b| key(a) == key(b));
        found
    }
}

#[cfg(test)]
mod tests;
