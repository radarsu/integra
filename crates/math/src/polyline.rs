//! Polylines (chains of points): thinned by Douglas–Peucker, resampled at even steps and
//! smoothed by Chaikin's corner cutting.
//!
//! Comparisons and basic float operations only, so planning that must come out the same on every
//! target (a settlement's roads, graded into the land, and its edge) uses them as well as
//! presentation (rope, lathed and swept profiles, a map's coasts).

use crate::vec::MIN_LENGTH;

/// `rounds` of Chaikin's corner cutting: each stretch from `a` to `b` becomes its points a
/// quarter and three quarters along (`a·0.75 + b·0.25`, `a·0.25 + b·0.75`), so every corner is
/// cut and the line rounds towards a quadratic B-spline. An open line keeps its two ends; a
/// `closed` one (its last point running on to its first) is cut round that join too, and comes
/// back twice as long each round, its new points `2k` and `2k + 1` on its stretch from point `k`
/// (what a caller carrying something per point gives each). A line of fewer than three points
/// comes back as it is.
pub fn chaikin<const N: usize>(points: &[[f32; N]], closed: bool, rounds: usize) -> Vec<[f32; N]> {
    let mut line = points.to_vec();
    if line.len() < 3 {
        return line;
    }
    for _ in 0..rounds {
        let n = line.len();
        let stretches = if closed { n } else { n - 1 };
        let mut cut = Vec::with_capacity(stretches * 2 + 2);
        if !closed {
            cut.push(line[0]);
        }
        for k in 0..stretches {
            let (a, b) = (line[k], line[(k + 1) % n]);
            cut.push(std::array::from_fn(|i| a[i] * 0.75 + b[i] * 0.25));
            cut.push(std::array::from_fn(|i| a[i] * 0.25 + b[i] * 0.75));
        }
        if !closed {
            cut.push(line[n - 1 - if crate::fault!("math.chaikin_open_end_moves") { 1 } else { 0 }]);
        }
        line = cut;
    }
    line
}

/// Douglas–Peucker: the points of an open 2-D polyline that keep it within `tolerance` of itself,
/// its ends always. A `tolerance` of 0 or less keeps every point, and so does a line of fewer
/// than three. A stretch whose ends meet (shorter than [`MIN_LENGTH`]) measures its points'
/// distance from that end, so a loop is not taken for a straight line.
pub fn simplify(points: &[[f32; 2]], tolerance: f32) -> Vec<[f32; 2]> {
    if tolerance <= 0.0 || points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (points[a], points[b]);
        let (dx, dz) = (pb[0] - pa[0], pb[1] - pa[1]);
        let len = (dx * dx + dz * dz).sqrt();
        let mut worst = (0.0f32, a);
        for (k, q) in points.iter().enumerate().take(b).skip(a + 1) {
            let (qx, qz) = (q[0] - pa[0], q[1] - pa[1]);
            let off = if len > MIN_LENGTH { (qx * dz - qz * dx).abs() / len } else { (qx * qx + qz * qz).sqrt() };
            if off > worst.0 {
                worst = (off, k);
            }
        }
        if worst.0 > tolerance {
            keep[worst.1] = true;
            stack.push((a, worst.1));
            stack.push((worst.1, b));
        }
    }
    points.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Points evenly spaced along a polyline about `step` apart (the whole length divided into the
/// nearest whole number of steps, at least one), its ends included. A line of fewer than two
/// points, or a `step` that is not positive, comes back as it is; a line of no length, as its two
/// ends.
pub fn resample<const N: usize>(points: &[[f32; N]], step: f32) -> Vec<[f32; N]> {
    if points.len() < 2 || step.is_nan() || step <= 0.0 {
        return points.to_vec();
    }
    let mut lengths = Vec::with_capacity(points.len());
    lengths.push(0.0f32);
    for w in points.windows(2) {
        let last = lengths[lengths.len() - 1];
        lengths.push(last + distance(w[0], w[1]));
    }
    let total = lengths[lengths.len() - 1];
    if total.is_nan() || total <= 0.0 {
        return vec![points[0], points[points.len() - 1]];
    }
    let count = (total / step + 0.5).floor().max(1.0) as usize;
    let mut out = Vec::with_capacity(count + 1);
    let mut seg = 0;
    for k in 0..=count {
        let s = total * k as f32 / count as f32;
        while seg + 2 < lengths.len() && lengths[seg + 1] < s {
            seg += 1;
        }
        let span = (lengths[seg + 1] - lengths[seg]).max(MIN_LENGTH);
        let t = ((s - lengths[seg]) / span).clamp(0.0, 1.0);
        let (a, b) = (points[seg], points[seg + 1]);
        out.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
    }
    out
}

fn distance<const N: usize>(a: [f32; N], b: [f32; N]) -> f32 {
    let mut sq = 0.0f32;
    for i in 0..N {
        let d = b[i] - a[i];
        sq += d * d;
    }
    sq.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplify_drops_what_lies_within_tolerance() {
        let line = [[0.0, 0.0], [1.0, 0.01], [2.0, 0.0], [3.0, 1.0]];
        assert_eq!(simplify(&line, 0.1), vec![[0.0, 0.0], [2.0, 0.0], [3.0, 1.0]]);
        // No tolerance: every point, even exactly collinear ones.
        let straight = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]];
        assert_eq!(simplify(&straight, 0.0), straight.to_vec());
        assert_eq!(simplify(&straight, 0.1), vec![[0.0, 0.0], [2.0, 0.0]]);
        // A loop is not a straight line.
        let lap = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
        assert!(simplify(&lap, 0.1).len() >= 4);
    }

    #[test]
    fn resample_is_even_and_keeps_its_ends() {
        let line = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let out = resample(&line, 2.4);
        assert_eq!(out.len(), 5);
        assert_eq!(out[0], line[0]);
        assert_eq!(out[4], line[1]);
        assert!((out[1][0] - 2.5).abs() < 1e-6);
        // Round the bend: every point on the line, the ends exact.
        let bend = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
        let out = resample(&bend, 0.5);
        assert_eq!((out.len(), out[0], out[out.len() - 1]), (5, bend[0], bend[2]));
    }

    #[test]
    fn chaikin_cuts_every_corner_and_keeps_an_open_line_s_ends() {
        let l = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]];
        assert_eq!(chaikin(&l, false, 1), vec![[0.0, 0.0], [1.0, 0.0], [3.0, 0.0], [4.0, 1.0], [4.0, 3.0], [4.0, 4.0]]);
        assert_eq!(chaikin(&l, false, 2).len(), 2 + 2 * 5);
        assert_eq!(chaikin(&l, false, 0), l.to_vec());
        // Closed: the join is cut too, twice as many points a round.
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let once = chaikin(&square, true, 1);
        assert_eq!(once.len(), 8);
        assert_eq!((once[6], once[7]), ([0.0, 3.0], [0.0, 1.0]), "the stretch from the last point back to the first");
        assert_eq!(chaikin(&square, true, 3).len(), 32);
        // Too short to have a corner: as it is.
        assert_eq!(chaikin(&[[1.0, 2.0], [3.0, 4.0]], false, 2), vec![[1.0, 2.0], [3.0, 4.0]]);
        assert_eq!(chaikin(&[[1.0, 2.0], [3.0, 4.0]], true, 2), vec![[1.0, 2.0], [3.0, 4.0]]);
        assert!(chaikin::<3>(&[], false, 2).is_empty());
    }

    /// The copies `chaikin` replaced, as they were: a settlement's roads (two rounds of an open
    /// line, its ends kept, a line of two as it is) and its edge (rounds of a closed one, each
    /// point's flag carried by the old point nearer it). The same bits, so every town plans as
    /// before.
    #[test]
    fn chaikin_is_bit_for_bit_the_corner_cutting_settlements_planned_with() {
        fn road_round(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
            if points.len() <= 2 {
                return points.to_vec();
            }
            let mut out = vec![points[0]];
            for w in points.windows(2) {
                let (a, b) = (w[0], w[1]);
                out.push([a[0] * 0.75 + b[0] * 0.25, a[1] * 0.75 + b[1] * 0.25]);
                out.push([a[0] * 0.25 + b[0] * 0.75, a[1] * 0.25 + b[1] * 0.75]);
            }
            out.push(points[points.len() - 1]);
            out
        }
        fn edge_round(line: &[([f32; 2], bool)]) -> Vec<([f32; 2], bool)> {
            let n = line.len();
            let mut out = Vec::with_capacity(n * 2);
            for k in 0..n {
                let ((a, fa), (b, fb)) = (line[k], line[(k + 1) % n]);
                out.push(([a[0] * 0.75 + b[0] * 0.25, a[1] * 0.75 + b[1] * 0.25], fa));
                out.push(([a[0] * 0.25 + b[0] * 0.75, a[1] * 0.25 + b[1] * 0.75], fb));
            }
            out
        }
        let bits = |l: &[[f32; 2]]| l.iter().flat_map(|p| p.map(f32::to_bits)).collect::<Vec<u32>>();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            // splitmix64
            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            let seed = z ^ (z >> 31);
            // Metres across a map, with every bit of a float's fraction in play.
            ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 900.0 + f32::from_bits((seed as u32) & 0x007f_ffff | 0x3f80_0000)
        };
        for len in 0..40 {
            let line: Vec<[f32; 2]> = (0..len).map(|_| [next(), next()]).collect();
            assert_eq!(bits(&chaikin(&line, false, 2)), bits(&road_round(&road_round(&line))), "a road of {len} points");
            if len >= 3 {
                let flags: Vec<bool> = (0..len).map(|k| k % 3 == 0).collect();
                let mut edge: Vec<([f32; 2], bool)> = line.iter().copied().zip(flags.iter().copied()).collect();
                let mut carried = flags.clone();
                for _ in 0..2 {
                    edge = edge_round(&edge);
                    carried = (0..carried.len()).flat_map(|k| [carried[k], carried[(k + 1) % carried.len()]]).collect();
                }
                let points: Vec<[f32; 2]> = edge.iter().map(|q| q.0).collect();
                assert_eq!(bits(&chaikin(&line, true, 2)), bits(&points), "an edge of {len} points");
                assert_eq!(carried, edge.iter().map(|q| q.1).collect::<Vec<bool>>(), "its flags, carried");
            }
        }
    }

    #[test]
    fn resample_survives_degenerate_lines() {
        assert!(resample::<2>(&[], 1.0).is_empty());
        assert_eq!(resample(&[[1.0, 2.0]], 1.0), vec![[1.0, 2.0]]);
        // No length: its two ends.
        assert_eq!(resample(&[[1.0, 2.0], [1.0, 2.0]], 1.0), vec![[1.0, 2.0], [1.0, 2.0]]);
        // A step of nothing (or worse) asks for nothing to change.
        let line = [[0.0, 0.0], [3.0, 0.0]];
        assert_eq!(resample(&line, 0.0), line.to_vec());
        assert_eq!(resample(&line, -1.0), line.to_vec());
        assert_eq!(resample(&line, f32::NAN), line.to_vec());
        // A step longer than the line: just its ends.
        assert_eq!(resample(&line, 100.0), line.to_vec());
    }
}
