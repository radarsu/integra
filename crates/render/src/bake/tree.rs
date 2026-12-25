//! The boxes light meets, as a tree a ray goes through nearest first: four child boxes a node, told
//! together, one a lane (Wald, Benthin and Boulos, *Getting Rid of Packets: Efficient SIMD
//! Single-Ray Traversal using Multi-branching BVHs*, 2008). Built by the surface-area heuristic
//! over [`BINS`] bins an axis (Wald, *On fast Construction of SAH-based Bounding Volume
//! Hierarchies*, 2007) down to single boxes, then each node takes its largest inner child's
//! children in its place until it holds four. A lane may answer for a box the ray just misses,
//! never the other way round (Ize, *Robust BVH Ray Traversal*, 2013): what is met is for the
//! caller to say.

use crate::frustum::Four;

/// Candidate splits an axis.
const BINS: usize = 12;
/// Levels split by the heuristic; deeper ones at the median, so that a walk's stack is bounded.
const DEEP: usize = 24;
/// At most three waiting a level: [`DEEP`] levels, then the median ones over 2³² boxes.
const STACK: usize = 3 * (DEEP + 32) + 1;
/// Set in a child that is a box, not a node.
const LEAF: u32 = 1 << 31;
/// A lane that holds nothing.
const NONE: u32 = u32::MAX;
/// What rounding may take off a lane's nearest or add to its farthest, as a share of it.
const SLACK: f32 = 1.0 + 8.0 * f32::EPSILON;
/// How far outside a box a ray that does not move along an axis may be along it and still be said
/// to meet it, metres: one along a face is (walls and rays both keep to round numbers).
const GRAZE: f32 = 1e-3;

type Box3 = ([f32; 3], [f32; 3]);

#[repr(C, align(16))]
struct Node {
    /// The children's lowest corners by axis, then their highest.
    sides: [[[f32; 4]; 3]; 2],
    child: [u32; 4],
}

pub(super) struct Tree {
    nodes: Vec<Node>,
    /// What a walk has still to look at, and where the ray enters it.
    stack: Vec<(u32, f32)>,
}

/// Building: a node of two children (`a`, `b`), or the box `a`.
struct Pair {
    bounds: Box3,
    a: u32,
    b: u32,
}

fn round(a: Box3, b: Box3) -> Box3 {
    (std::array::from_fn(|k| a.0[k].min(b.0[k])), std::array::from_fn(|k| a.1[k].max(b.1[k])))
}

const EMPTY: Box3 = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);

/// Half a box's surface.
fn surface((lo, hi): Box3) -> f32 {
    let [x, y, z] = std::array::from_fn(|k| (hi[k] - lo[k]).max(0.0));
    x * y + y * z + z * x
}

impl Tree {
    pub(super) fn new(boxes: &[Box3]) -> Tree {
        let mut nodes = Vec::new();
        if !boxes.is_empty() {
            let mut pairs = Vec::with_capacity(2 * boxes.len());
            let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
            split(boxes, &mut order, 0, &mut pairs);
            gather(&pairs, 0, &mut nodes);
        }
        Tree { nodes, stack: vec![(0, 0.0); STACK] }
    }

    /// Hands `meet` the boxes the ray from `o` along `d` enters within `reach`, about nearest
    /// first, until it says to stop: it answers how far the ray goes on from there (none: no
    /// further).
    #[inline]
    pub(super) fn walk(&mut self, o: [f32; 3], d: [f32; 3], reach: f32, mut meet: impl FnMut(u32, f32) -> Option<f32>) {
        if self.nodes.is_empty() {
            return;
        }
        // An axis the ray does not move along: as if it did by so little that it crosses none of
        // the slab it is in and reaches none it is not in.
        let still = d.map(|d| d.abs() < 1e-30);
        let inverse: [f32; 3] = std::array::from_fn(|k| if still[k] { 1e30 } else { 1.0 / d[k] });
        let from = [-GRAZE, GRAZE].map(|off| -> [Four; 3] {
            std::array::from_fn(|k| Four::splat(if still[k] { off - o[k] } else { -o[k] }))
        });
        let by = inverse.map(Four::splat);
        let near = inverse.map(|i| usize::from(i < 0.0));
        let mut limit = reach;
        let (nodes, stack) = (&self.nodes[..], &mut self.stack[..]);
        stack[0] = (0, 0.0);
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (child, at) = stack[top];
            if at > limit * SLACK {
                continue;
            }
            if child & LEAF != 0 {
                match meet(child & !LEAF, limit) {
                    Some(on) => limit = on,
                    None => return,
                }
                continue;
            }
            let node = &nodes[child as usize];
            let side = |far: usize, k: usize| Four::of(node.sides[near[k] ^ far][k]).plus(from[far][k]).times(by[k]);
            let enter = side(0, 0).most(side(0, 1)).most(side(0, 2)).most(Four::splat(0.0));
            let leave = side(1, 0).least(side(1, 1)).least(side(1, 2)).times(Four::splat(SLACK));
            let mut met = enter.at_most(leave).and(enter.at_most(Four::splat(limit * SLACK))).bits();
            let enter = enter.lanes();
            // The farthest first, so that the nearest is taken next.
            let first = top;
            while met != 0 {
                let lane = met.trailing_zeros() as usize;
                met &= met - 1;
                let entry = (node.child[lane], enter[lane]);
                let mut at = top;
                while at > first && stack[at - 1].1 < entry.1 {
                    stack[at] = stack[at - 1];
                    at -= 1;
                }
                stack[at] = entry;
                top += 1;
            }
        }
    }
}

/// `order`'s boxes as pairs, the first pair round all of them.
fn split(boxes: &[Box3], order: &mut [u32], depth: usize, pairs: &mut Vec<Pair>) -> u32 {
    let index = pairs.len() as u32;
    let bounds = order.iter().fold(EMPTY, |all, &i| round(all, boxes[i as usize]));
    if let [one] = *order {
        pairs.push(Pair { bounds, a: one, b: NONE });
        return index;
    }
    // Twice each centre.
    let centre = |i: u32, k: usize| boxes[i as usize].0[k] + boxes[i as usize].1[k];
    let spread: Box3 = order
        .iter()
        .fold(EMPTY, |all, &i| round(all, ([0, 1, 2].map(|k| centre(i, k)), [0, 1, 2].map(|k| centre(i, k)))));
    let bin = |i: u32, k: usize| {
        let share = (centre(i, k) - spread.0[k]) / (spread.1[k] - spread.0[k]);
        ((share * BINS as f32) as usize).min(BINS - 1)
    };
    // The cheapest split: what either side's surface times its boxes comes to.
    let mut best: Option<(f32, usize, usize)> = None;
    if depth < DEEP {
        for k in 0..3 {
            if !(spread.1[k] > spread.0[k]) {
                continue;
            }
            let mut bins = [(EMPTY, 0u32); BINS];
            for &i in order.iter() {
                let b = &mut bins[bin(i, k)];
                *b = (round(b.0, boxes[i as usize]), b.1 + 1);
            }
            let mut after = [0.0f32; BINS];
            let mut all = (EMPTY, 0u32);
            for at in (1..BINS).rev() {
                all = (round(all.0, bins[at].0), all.1 + bins[at].1);
                after[at] = surface(all.0) * all.1 as f32;
            }
            let mut all = (EMPTY, 0u32);
            for at in 1..BINS {
                all = (round(all.0, bins[at - 1].0), all.1 + bins[at - 1].1);
                if all.1 == 0 || all.1 as usize == order.len() {
                    continue;
                }
                let cost = surface(all.0) * all.1 as f32 + after[at];
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, k, at));
                }
            }
        }
    }
    let middle = match best {
        Some((_, k, at)) => {
            // Those before the split first, each side in the order it was.
            order.sort_by_key(|&i| bin(i, k) >= at);
            order.partition_point(|&i| bin(i, k) < at)
        }
        None => {
            let k = (0..3).fold(0, |m, k| if spread.1[k] - spread.0[k] > spread.1[m] - spread.0[m] { k } else { m });
            order.sort_by(|&a, &b| centre(a, k).total_cmp(&centre(b, k)));
            order.len() / 2
        }
    };
    pairs.push(Pair { bounds, a: 0, b: 0 });
    let (first, second) = order.split_at_mut(middle);
    let a = split(boxes, first, depth + 1, pairs);
    let b = split(boxes, second, depth + 1, pairs);
    pairs[index as usize].a = a;
    pairs[index as usize].b = b;
    index
}

/// Pair `root` as a node of up to four, and those under it.
fn gather(pairs: &[Pair], root: u32, nodes: &mut Vec<Node>) -> u32 {
    let index = nodes.len() as u32;
    let mut held = [root, NONE, NONE, NONE];
    let mut count = 1;
    while count < 4 {
        let widest = (0..count).filter(|&k| pairs[held[k] as usize].b != NONE).max_by(|&a, &b| {
            surface(pairs[held[a] as usize].bounds).total_cmp(&surface(pairs[held[b] as usize].bounds))
        });
        let Some(k) = widest else { break };
        let pair = &pairs[held[k] as usize];
        held[k] = pair.a;
        held[count] = pair.b;
        count += 1;
    }
    let mut node = Node { sides: [[[f32::INFINITY; 4]; 3], [[f32::NEG_INFINITY; 4]; 3]], child: [NONE; 4] };
    for lane in 0..count {
        let (lo, hi) = pairs[held[lane] as usize].bounds;
        for k in 0..3 {
            node.sides[0][k][lane] = lo[k];
            node.sides[1][k][lane] = hi[k];
        }
    }
    nodes.push(node);
    for lane in 0..count {
        let pair = &pairs[held[lane] as usize];
        let child = if pair.b == NONE { pair.a | LEAF } else { gather(pairs, held[lane], nodes) };
        nodes[index as usize].child[lane] = child;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(seed: u32) -> impl FnMut() -> f32 {
        let mut state = seed;
        move || {
            state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            ((state >> 12 ^ state) >> 8) as f32 / 16_777_216.0
        }
    }

    /// Boxes of every size, some flat, some points, some one on another; every one a ray meets
    /// within its reach is handed over, whatever the ray's direction.
    #[test]
    fn a_ray_is_handed_every_box_it_meets() {
        let mut next = numbers(5);
        for count in [1, 2, 3, 4, 5, 9, 64, 700] {
            let boxes: Vec<Box3> = (0..count)
                .map(|i| {
                    let lo = [0, 1, 2].map(|_| (next() * 40.0 - 20.0).round());
                    let size = [0, 1, 2].map(|k| if (i + k) % 5 == 0 { 0.0 } else { next() * next() * 9.0 });
                    if i % 11 == 10 { ([1.0; 3], [2.0; 3]) } else { (lo, std::array::from_fn(|k| lo[k] + size[k])) }
                })
                .collect();
            let mut tree = Tree::new(&boxes);
            for ray in 0..400 {
                let o = [0, 1, 2].map(|_| (next() * 60.0 - 30.0).round());
                let mut d = [0, 1, 2].map(|k| if (ray >> k) % 4 == 0 { 0.0 } else { next() * 2.0 - 1.0 });
                if d == [0.0; 3] {
                    d[ray % 3] = -1.0;
                }
                let d = integra_math::vec::normalize_or(d, [0.0, 1.0, 0.0]);
                let reach = next() * 60.0;
                let mut handed = std::collections::BTreeSet::new();
                tree.walk(o, d, reach, |i, limit| {
                    assert!(handed.insert(i), "box {i} twice");
                    Some(limit)
                });
                let meets = |b: &Box3| {
                    integra_math::ray::intersect(b.0, b.1, o, d).is_some_and(|(near, far)| near <= reach && far >= 0.0)
                };
                for (i, b) in boxes.iter().enumerate() {
                    assert!(!meets(b) || handed.contains(&(i as u32)), "{count} boxes: {o:?} {d:?} misses {b:?}");
                }
                // Cut short at the nearest, it is still the nearest of all.
                let near = |i: u32| {
                    let b = boxes[i as usize];
                    integra_math::ray::intersect(b.0, b.1, o, d).filter(|(_, far)| *far >= 0.0).map(|(near, _)| near)
                };
                let mut found = f32::INFINITY;
                tree.walk(o, d, reach, |i, limit| {
                    found = near(i).map_or(found, |t| found.min(t));
                    Some(limit.min(found))
                });
                let nearest = (0..count as u32)
                    .filter(|&i| meets(&boxes[i as usize]))
                    .filter_map(near)
                    .fold(f32::INFINITY, f32::min);
                assert_eq!(if found <= reach { found } else { f32::INFINITY }, nearest, "{count} boxes: {o:?} {d:?}");
            }
        }
    }

    #[test]
    fn a_tree_of_nothing_is_met_nowhere() {
        Tree::new(&[]).walk([0.0; 3], [0.0, 1.0, 0.0], 10.0, |_, _| panic!("nothing is there"));
    }
}
