//! A worn trail along the course (`shape.path`): its line follows the course's, offset and
//! meandering; its height is the ground's along that line, averaged and then kept within a
//! grade, so where the land steps it climbs on a ramp cut into the step above and built out over
//! the one below (a sunken lane, an embankment). The ground is laid to that height across the
//! trail's width and blended back into the land over its shoulders; its landings are level discs
//! on it at its height there (where a game sets camps and sites down). Every sample keeps its
//! distance to the trail's line, which zones may ask for (a trail's own ground).

use integra_math::ease::smoothstep;

use crate::course::{self, Course};
use crate::grid::{Grid, Heightfield};
use crate::num::{derive, lerp, max, min, salt};
use crate::recipe::PathSpec;

/// Lay the path over `ground`, recording its line and every sample's distance to it in `course`.
pub fn lay(ground: &mut Heightfield, spec: &PathSpec, course: &mut Course, seed: u64) {
    let frame = ground.frame;
    let inset = spec.width * 0.5 + spec.shoulder;
    let line = course.line.offset(frame, spec.offset, spec.meander.as_ref(), derive(seed, salt("path")), inset);
    let window = (spec.smooth / frame.cell * 0.5).round().max(1.0) as usize;
    let mut height = course::profile(ground, &line, window);
    // Level where it lands, at the highest the ground along the path rises to across the
    // landing (so a landing never digs a hollow for water to stand in), held across it.
    let raw = course::profile(ground, &line, 0);
    let landings: Vec<([f32; 2], f32, f32)> = spec
        .landings
        .iter()
        .map(|&[along, radius]| {
            let (at, k) = line.at(along);
            let s = line.s[k];
            let within: Vec<usize> = (0..line.s.len()).filter(|&m| (line.s[m] - s).abs() <= radius).collect();
            let level = within.iter().fold(height[k], |m, &w| max(m, raw[w]));
            for &w in &within {
                height[w] = level;
            }
            (at, radius, level)
        })
        .collect();
    limit_grade(&mut height, &line.s, spec.grade);
    for h in &mut height {
        *h -= spec.cut;
    }
    let nearest = line.field(frame);
    let mut distance = Grid::new(frame.nx, frame.nz, 0.0f32);
    let half = spec.width * 0.5;
    for (k, n) in nearest.iter().enumerate() {
        distance.data[k] = n.distance;
        let w = 1.0 - smoothstep(half, half + spec.shoulder, n.distance);
        if w > 0.0 {
            let h = ground.heights.data[k];
            ground.heights.data[k] = lerp(h, line.interpolate(&height, n), w);
        }
    }
    for &(at, radius, level) in &landings {
        let reach = radius + spec.shoulder;
        let (i0, j0) = frame.nearest(at[0] - reach, at[1] - reach);
        let (i1, j1) = frame.nearest(at[0] + reach, at[1] + reach);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let [x, z] = frame.position(i, j);
                let d = ((x - at[0]) * (x - at[0]) + (z - at[1]) * (z - at[1])).sqrt();
                let w = 1.0 - smoothstep(radius, reach, d);
                if w > 0.0 {
                    let k = ground.heights.index(i, j);
                    ground.heights.data[k] = lerp(ground.heights.data[k], level, w);
                }
            }
        }
    }
    course.path = Some(line);
    course.path_distance = Some(distance);
}

/// Keep `height` (one value per point at arc lengths `s`) within `grade` rise per run: the mean
/// of a forward and a backward pass, each never changing faster than the grade, so a step is
/// climbed on a ramp centred on it.
pub fn limit_grade(height: &mut [f32], s: &[f32], grade: f32) {
    let n = height.len();
    let mut forward = height.to_vec();
    for k in 1..n {
        let reach = grade * (s[k] - s[k - 1]);
        forward[k] = max(forward[k - 1] - reach, min(forward[k - 1] + reach, forward[k]));
    }
    let mut backward = height.to_vec();
    for k in (0..n.saturating_sub(1)).rev() {
        let reach = grade * (s[k + 1] - s[k]);
        backward[k] = max(backward[k + 1] - reach, min(backward[k + 1] + reach, backward[k]));
    }
    for k in 0..n {
        height[k] = (forward[k] + backward[k]) * 0.5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_climbed_on_a_ramp_no_steeper_than_the_grade() {
        let s: Vec<f32> = (0..100).map(|k| k as f32).collect();
        let mut h: Vec<f32> = (0..100).map(|k| if k < 50 { 0.0 } else { 6.0 }).collect();
        limit_grade(&mut h, &s, 0.3);
        for k in 1..100 {
            assert!((h[k] - h[k - 1]).abs() <= 0.3 + 1e-5, "{k}: {} to {}", h[k - 1], h[k]);
        }
        assert!(h[0].abs() < 1e-5 && (h[99] - 6.0).abs() < 1e-5, "it meets the ground away from the step");
        assert!((h[49] + h[50] - 6.0).abs() < 0.31, "the ramp is centred on the step");
    }
}
