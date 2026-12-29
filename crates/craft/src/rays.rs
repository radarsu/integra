//! What a ray meets of a mesh: a tree of boxes over its triangles.

use integra_model::math::V3;

/// Triangles in a leaf.
const LEAF: usize = 4;
/// Places a box may be cut at, along its longest side.
const CUTS: usize = 12;

pub struct Rays {
    boxes: Vec<Node>,
    /// The corners of each triangle, in the tree's order, and which it was.
    corners: Vec<[V3; 3]>,
    was: Vec<u32>,
}

struct Node {
    lo: V3,
    hi: V3,
    /// Its triangles, or (none) its second child: the first follows it.
    first: u32,
    count: u32,
}

/// Where a ray meets a triangle.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub along: f32,
    pub triangle: usize,
    /// How much of each corner.
    pub of: [f32; 3],
    /// It came from inside.
    pub back: bool,
}

impl Rays {
    pub fn new(points: &[V3], triangles: &[[u32; 3]]) -> Rays {
        let all: Vec<[V3; 3]> = triangles.iter().map(|t| t.map(|i| points[i as usize])).collect();
        let mut order: Vec<u32> = (0..all.len() as u32).collect();
        let mut boxes = Vec::with_capacity(all.len());
        split(&all, &mut order, 0, &mut boxes);
        Rays { boxes, corners: order.iter().map(|i| all[*i as usize]).collect(), was: order }
    }

    /// Every triangle met between `from` and `to` along the ray, in no order; `met` says whether to go on.
    pub fn each(&self, origin: V3, dir: V3, from: f32, to: f32, mut met: impl FnMut(Hit) -> bool) {
        self.walk(origin, dir, from, to, |hit| if met(hit) { to } else { f32::NEG_INFINITY });
    }

    /// The first triangle met.
    pub fn first(&self, origin: V3, dir: V3, from: f32, to: f32) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        self.walk(origin, dir, from, to, |hit| {
            best = Some(hit);
            hit.along
        });
        best
    }

    /// `met` gives how far along the ray still matters.
    fn walk(&self, origin: V3, dir: V3, from: f32, mut to: f32, mut met: impl FnMut(Hit) -> f32) {
        let over = V3::new(1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z);
        let mut stack = [0u32; 64];
        let mut deep = 1;
        if self.boxes.is_empty() {
            return;
        }
        while deep > 0 {
            deep -= 1;
            let mut at = stack[deep] as usize;
            loop {
                let node = &self.boxes[at];
                let (a, b) = ((node.lo - origin).mul_elem(over), (node.hi - origin).mul_elem(over));
                let (near, far) = (a.min(b), a.max(b));
                let enter = near.x.max(near.y).max(near.z).max(from);
                if enter > far.x.min(far.y).min(far.z).min(to) {
                    break;
                }
                if node.count == 0 {
                    stack[deep] = node.first;
                    deep += 1;
                    at += 1;
                    continue;
                }
                for i in node.first as usize..(node.first + node.count) as usize {
                    if let Some(mut hit) = meets(self.corners[i], origin, dir, from, to) {
                        hit.triangle = self.was[i] as usize;
                        to = met(hit);
                        if to < from {
                            return;
                        }
                    }
                }
                break;
            }
        }
    }
}

fn meets([a, b, c]: [V3; 3], origin: V3, dir: V3, from: f32, to: f32) -> Option<Hit> {
    let (ab, ac) = (b - a, c - a);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-20 {
        return None;
    }
    let s = (origin - a) * (1.0 / det);
    let v = s.dot(p);
    let q = s.cross(ab);
    let w = dir.dot(q);
    let along = ac.dot(q);
    let inside = v >= 0.0 && w >= 0.0 && v + w <= 1.0 && along >= from && along <= to;
    inside.then_some(Hit { along, triangle: 0, of: [1.0 - v - w, v, w], back: det < 0.0 })
}

fn split(all: &[[V3; 3]], order: &mut [u32], start: usize, boxes: &mut Vec<Node>) {
    let bounds = |of: &[u32]| {
        of.iter().flat_map(|i| all[*i as usize]).fold((V3::splat(f32::MAX), V3::splat(f32::MIN)), |(lo, hi), p| (lo.min(p), hi.max(p)))
    };
    let middle = |i: u32| {
        let [a, b, c] = all[i as usize];
        (a + b + c) * (1.0 / 3.0)
    };
    let (lo, hi) = bounds(order);
    let at = boxes.len();
    boxes.push(Node { lo, hi, first: start as u32, count: order.len() as u32 });
    if order.len() <= LEAF {
        return;
    }
    let (from, to) = order.iter().fold((V3::splat(f32::MAX), V3::splat(f32::MIN)), |(a, b), i| (a.min(middle(*i)), b.max(middle(*i))));
    let wide = (to - from).to_array();
    let axis = (0..3).max_by(|a, b| wide[*a].total_cmp(&wide[*b])).expect("three");
    let cut = |i: u32| (((middle(i).to_array()[axis] - from.to_array()[axis]) / wide[axis] * CUTS as f32) as usize).min(CUTS - 1);
    // Where the two halves' surfaces, each times its triangles, come to least.
    let surface = |(lo, hi): (V3, V3)| {
        let d = hi - lo;
        d.x * d.y + d.y * d.z + d.z * d.x
    };
    let cost = |k: usize| {
        let (a, b): (Vec<u32>, Vec<u32>) = order.iter().partition(|i| cut(**i) < k);
        if a.is_empty() || b.is_empty() { f32::MAX } else { surface(bounds(&a)) * a.len() as f32 + surface(bounds(&b)) * b.len() as f32 }
    };
    let half = if wide[axis] < 1e-12 {
        order.len() / 2
    } else {
        let best = (1..CUTS).map(|k| (cost(k), k)).min_by(|a, b| a.0.total_cmp(&b.0)).expect("some").1;
        order.sort_by_key(|i| cut(*i) >= best);
        order.iter().position(|i| cut(*i) >= best).filter(|n| *n > 0).unwrap_or(order.len() / 2)
    };
    let (a, b) = order.split_at_mut(half);
    split(all, a, start, boxes);
    boxes[at].first = boxes.len() as u32;
    boxes[at].count = 0;
    split(all, b, start + half, boxes);
}

/// The `i`th of `n` directions over the half of the sphere `up` is the middle of, more of them the nearer to
/// it as light falls; `turn` (0..1) turns them all.
pub fn over(up: V3, i: u32, n: u32, turn: [f32; 2]) -> V3 {
    let (across, side) = square(up);
    let r2 = ((i as f32 + turn[0]) / n as f32).fract();
    let angle = std::f32::consts::TAU * ((i as f32 * 0.618_034) + turn[1]).fract();
    let (r, (sin, cos)) = (r2.sqrt(), angle.sin_cos());
    (across * (r * cos) + side * (r * sin) + up * (1.0 - r2).max(0.0).sqrt()).normalize()
}

/// Two directions square to `up` and each other.
pub fn square(up: V3) -> (V3, V3) {
    let across = up.cross(if up.x.abs() < 0.8 { V3::X } else { V3::Y }).normalize();
    (across, up.cross(across))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box about the origin, `half` each way.
    fn cube(half: f32) -> (Vec<V3>, Vec<[u32; 3]>) {
        let points = (0..8).map(|i| V3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2) as f32) * (2.0 * half) - V3::splat(half)).collect();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        (points, quads.iter().flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]]).collect())
    }

    #[test]
    fn a_ray_out_of_a_box_meets_its_back_and_one_into_it_its_front() {
        let (points, triangles) = cube(1.0);
        let rays = Rays::new(&points, &triangles);
        let out = rays.first(V3::ZERO, V3::new(0.1, 0.2, 1.0).normalize(), 0.0, 9.0).unwrap();
        assert!(out.back && (out.along - 1.0246951).abs() < 1e-4, "{out:?}");
        let into = rays.first(V3::new(0.3, 0.2, 5.0), -V3::Z, 0.0, 9.0).unwrap();
        assert!(!into.back && (into.along - 4.0).abs() < 1e-4, "{into:?}");
        let mut all = 0;
        rays.each(V3::new(0.3, 0.2, 5.0), -V3::Z, 0.0, 9.0, |_| {
            all += 1;
            true
        });
        assert_eq!(all, 2);
        assert!(rays.first(V3::new(3.0, 0.2, 5.0), -V3::Z, 0.0, 9.0).is_none());
    }

    #[test]
    fn the_tree_finds_what_trying_every_triangle_finds() {
        // A bumpy sheet: many triangles, no two boxes alike.
        let n = 24;
        let at = |i: usize| V3::new((i % n) as f32, ((i * i) % 7) as f32 * 0.3, (i / n) as f32);
        let points: Vec<V3> = (0..n * n).map(at).collect();
        let mut triangles = Vec::new();
        for i in (0..n * (n - 1)).filter(|i| i % n + 1 < n) {
            let [a, b, c, d] = [i, i + 1, i + n, i + n + 1].map(|v| v as u32);
            triangles.extend([[a, c, b], [b, c, d]]);
        }
        let rays = Rays::new(&points, &triangles);
        for k in 0..300 {
            let origin = V3::new(k as f32 * 0.07, 6.0, k as f32 * 0.031);
            let dir = V3::new((k % 13) as f32 * 0.1 - 0.6, -1.0, (k % 5) as f32 * 0.2 - 0.4).normalize();
            let tried = triangles.iter().filter_map(|t| meets(t.map(|i| points[i as usize]), origin, dir, 0.0, 99.0));
            let nearest = tried.map(|h| h.along).fold(f32::INFINITY, f32::min);
            let found = rays.first(origin, dir, 0.0, 99.0).map_or(f32::INFINITY, |h| h.along);
            assert!(found == nearest || (found - nearest).abs() < 1e-4, "ray {k}: {found} against {nearest}");
        }
    }
}
