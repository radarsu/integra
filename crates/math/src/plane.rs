//! Geometry on a plane (`[x, z]` across the ground, or any 2D frame): segments and polygons.
//!
//! Basic operations and `sqrt` only, so rules may use them: the same inputs give the same bits on
//! every target.

#[inline]
fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

#[inline]
fn dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// The z of the cross product of `u - o` and `v - o`: positive when `o → u → v` turns
/// anticlockwise (x right, y up), 0 when they are in line.
#[inline]
pub fn turn(o: [f32; 2], u: [f32; 2], v: [f32; 2]) -> f32 {
    (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0])
}

/// How far `a` is from `b`.
#[inline]
pub fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

/// The point of the segment `a`–`b` nearest `p`, and how far along it that is (0 at `a`, 1 at
/// `b`). A segment of no length is its point `a`.
#[inline]
pub fn closest_on_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> ([f32; 2], f32) {
    let u = sub(b, a);
    let len2 = dot(u, u);
    let t = if len2 > 0.0 { (dot(sub(p, a), u) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ([a[0] + u[0] * t, a[1] + u[1] * t], t)
}

/// How far `p` is from the segment `a`–`b`.
#[inline]
pub fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    distance(p, closest_on_segment(p, a, b).0)
}

/// Whether the segments `a`–`b` and `c`–`d` cross at a point inside both (touching at an end, or
/// lying in line, is no crossing).
#[inline]
pub fn segments_cross(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let (d1, d2) = (turn(a, b, c), turn(a, b, d));
    let (d3, d4) = (turn(c, d, a), turn(c, d, b));
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// The least distance between the segments `a`–`b` and `p`–`q`: 0 where they cross.
pub fn segments_distance(a: [f32; 2], b: [f32; 2], p: [f32; 2], q: [f32; 2]) -> f32 {
    let (d1, d2, d3, d4) = (turn(p, q, a), turn(p, q, b), turn(a, b, p), turn(a, b, q));
    if ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0)) {
        return 0.0;
    }
    let to = |s0: [f32; 2], s1: [f32; 2], x: [f32; 2]| {
        let d = sub(x, closest_on_segment(x, s0, s1).0);
        dot(d, d)
    };
    to(a, b, p).min(to(a, b, q)).min(to(p, q, a)).min(to(p, q, b)).sqrt()
}

/// Whether `p` is inside the polygon `points` (corners in order, either way round; the even-odd
/// rule). A polygon of fewer than three corners holds nothing.
pub fn inside_polygon(points: &[[f32; 2]], p: [f32; 2]) -> bool {
    let Some(&last) = points.last() else { return false };
    let mut inside = false;
    let mut pj = last;
    for &pi in points {
        if (pi[1] > p[1]) != (pj[1] > p[1]) && p[0] < (pj[0] - pi[0]) * (p[1] - pi[1]) / (pj[1] - pi[1]) + pi[0] {
            inside = !inside;
        }
        pj = pi;
    }
    inside
}

/// How far `p` is from the nearest edge of the polygon `points`, which edge that is (from corner
/// `i` to the next, the last edge closing the polygon), and the point of it nearest `p`. The
/// first edge wins a tie. `None` for a polygon with no corners.
pub fn polygon_edge_distance(points: &[[f32; 2]], p: [f32; 2]) -> Option<(f32, usize, [f32; 2])> {
    let first = *points.first()?;
    let mut best = (f32::INFINITY, 0, first);
    for i in 0..points.len() {
        let (q, _) = closest_on_segment(p, points[i], points[(i + 1) % points.len()]);
        let d = distance(p, q);
        if d < best.0 {
            best = (d, i, q);
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments() {
        let (a, b) = ([0.0, 0.0], [4.0, 0.0]);
        assert_eq!(closest_on_segment([2.0, 3.0], a, b), ([2.0, 0.0], 0.5));
        assert_eq!(closest_on_segment([-2.0, 1.0], a, b), ([0.0, 0.0], 0.0));
        assert_eq!(closest_on_segment([9.0, 1.0], a, a), ([0.0, 0.0], 0.0));
        assert_eq!(segment_distance([7.0, 4.0], a, b), 5.0);
        assert!(segments_cross(a, b, [2.0, -1.0], [2.0, 1.0]));
        assert!(!segments_cross(a, b, [2.0, 0.0], [2.0, 1.0]), "touching at an end");
        assert!(!segments_cross(a, b, [5.0, 0.0], [6.0, 0.0]), "in line");
        assert_eq!(segments_distance(a, b, [2.0, -1.0], [2.0, 1.0]), 0.0);
        assert_eq!(segments_distance(a, b, [2.0, 2.0], [2.0, 5.0]), 2.0);
    }

    #[test]
    fn polygons() {
        let square = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        assert!(inside_polygon(&square, [1.0, 1.0]));
        assert!(!inside_polygon(&square, [3.0, 1.0]));
        assert!(!inside_polygon(&[], [0.0, 0.0]));
        assert_eq!(polygon_edge_distance(&square, [1.0, 0.5]), Some((0.5, 0, [1.0, 0.0])));
        assert_eq!(polygon_edge_distance(&square, [1.0, 2.5]), Some((0.5, 2, [1.0, 2.0])));
        assert_eq!(polygon_edge_distance(&[], [0.0, 0.0]), None);
    }
}
