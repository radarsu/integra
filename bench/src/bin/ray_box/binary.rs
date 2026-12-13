//! three-mesh-bvh's binary BVH (gkjohnson/three-mesh-bvh, `src/core`), ported for the whole-query
//! comparison. Build as its defaults (`strategy: CENTER`, `targetLeafSize: 10`, `maxDepth: 40`):
//! split at the middle of the centroid bounds' longest edge, centroids below the plane to the
//! left, a leaf when either side would be empty. Nodes are depth-first, 32 bytes: bounds, then
//! the right child's index and split axis (the left child follows its parent) or a leaf's range.
//! The query is `raycastFirst`'s order (the child on the ray's side of the split axis first)
//! with `intersectsNodeBounds` as the node test, ending at the first exact hit as an any-hit
//! cast does. One change in its favour: the reciprocal direction is computed once per ray, where
//! `intersectsNodeBounds` divides for every node. Node bounds are padded at build by `pad`, so
//! rounding in the node test cannot cull a hull the exact test (`Segment::crosses`) would hit.

use integra_kernel::math::Vec3;
use integra_spatial::{Hull, Segment};

const LEAF: u32 = 1 << 31;
const TARGET_LEAF: usize = 10;
const MAX_DEPTH: usize = 40;

#[derive(Clone, Copy)]
struct Node {
    min: [f32; 3],
    max: [f32; 3],
    /// Leaf: first hull. Internal: the right child's index.
    a: u32,
    /// Leaf: `LEAF | count`. Internal: split axis.
    b: u32,
}

pub struct Binary {
    nodes: Vec<Node>,
    hulls: Vec<Hull>,
}

fn centroid(h: &Hull) -> [f32; 3] {
    ((h.bounds.min + h.bounds.max) * 0.5).into_array()
}

fn build(hulls: &[Hull], order: &mut [u32], offset: usize, nodes: &mut Vec<Node>, pad: f32, depth: usize) {
    let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for &i in order.iter() {
        let h = &hulls[i as usize];
        let (lo, hi, c) = (h.bounds.min.into_array(), h.bounds.max.into_array(), centroid(h));
        for k in 0..3 {
            min[k] = min[k].min(lo[k]);
            max[k] = max[k].max(hi[k]);
            low[k] = low[k].min(c[k]);
            high[k] = high[k].max(c[k]);
        }
    }
    let index = nodes.len();
    nodes.push(Node {
        min: min.map(|v| v - pad),
        max: max.map(|v| v + pad),
        a: offset as u32,
        b: LEAF | order.len() as u32,
    });
    if order.len() <= TARGET_LEAF || depth >= MAX_DEPTH {
        return;
    }
    let extent = [high[0] - low[0], high[1] - low[1], high[2] - low[2]];
    let axis = (0..3).fold(0, |best, k| if extent[k] > extent[best] { k } else { best });
    if !(extent[axis] > 0.0) {
        return;
    }
    let plane = (low[axis] + high[axis]) / 2.0;
    let mut split = 0;
    for i in 0..order.len() {
        if centroid(&hulls[order[i] as usize])[axis] < plane {
            order.swap(i, split);
            split += 1;
        }
    }
    if split == 0 || split == order.len() {
        return;
    }
    let (left, right) = order.split_at_mut(split);
    build(hulls, left, offset, nodes, pad, depth + 1);
    let right_index = nodes.len();
    build(hulls, right, offset + split, nodes, pad, depth + 1);
    nodes[index].a = right_index as u32;
    nodes[index].b = axis as u32;
}

struct Cast {
    origin: [f32; 3],
    direction: [f32; 3],
    inverse: [f32; 3],
    far: f32,
}

impl Cast {
    /// `intersectsNodeBounds` with `near` 0, line for line.
    #[inline(always)]
    fn bounds(&self, n: &Node) -> bool {
        let slab = |k: usize| {
            let (lo, hi) = if self.inverse[k] >= 0.0 { (n.min[k], n.max[k]) } else { (n.max[k], n.min[k]) };
            ((lo - self.origin[k]) * self.inverse[k], (hi - self.origin[k]) * self.inverse[k])
        };
        let (mut tmin, mut tmax) = slab(0);
        let (tymin, tymax) = slab(1);
        if tmin > tymax || tymin > tmax {
            return false;
        }
        if tymin > tmin || tmin.is_nan() {
            tmin = tymin;
        }
        if tymax < tmax || tmax.is_nan() {
            tmax = tymax;
        }
        let (tzmin, tzmax) = slab(2);
        if tmin > tzmax || tzmin > tmax {
            return false;
        }
        if tzmin > tmin || tmin.is_nan() {
            tmin = tzmin;
        }
        if tzmax < tmax || tmax.is_nan() {
            tmax = tzmax;
        }
        tmin <= self.far && tmax >= 0.0
    }
}

impl Binary {
    pub fn new(hulls: &[Hull], pad: f32) -> Binary {
        let mut order: Vec<u32> = (0..hulls.len() as u32).collect();
        let mut nodes = Vec::new();
        if !hulls.is_empty() {
            build(hulls, &mut order, 0, &mut nodes, pad, 0);
        }
        Binary { nodes, hulls: order.iter().map(|&i| hulls[i as usize].clone()).collect() }
    }

    pub fn clear(&self, line: &Segment) -> bool {
        let from = line.from();
        let delta = line.to() - from;
        let far = delta.length();
        if !(far > 0.0) || self.nodes.is_empty() {
            return line.clear_of(&self.hulls);
        }
        let direction: Vec3 = delta * (1.0 / far);
        let direction = direction.into_array();
        let cast = Cast { origin: from.into_array(), direction, inverse: direction.map(|d| 1.0 / d), far };
        !(cast.bounds(&self.nodes[0]) && self.any(0, line, &cast))
    }

    fn any(&self, index: usize, line: &Segment, cast: &Cast) -> bool {
        let node = &self.nodes[index];
        if node.b & LEAF != 0 {
            let first = node.a as usize;
            return self.hulls[first..first + (node.b & !LEAF) as usize].iter().any(|h| line.crosses(h));
        }
        let (near, far) = if cast.direction[node.b as usize] >= 0.0 {
            (index + 1, node.a as usize)
        } else {
            (node.a as usize, index + 1)
        };
        (cast.bounds(&self.nodes[near]) && self.any(near, line, cast))
            || (cast.bounds(&self.nodes[far]) && self.any(far, line, cast))
    }
}
