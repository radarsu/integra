//! Views: the reaches of a course that are looked along from end to end (`view` of a
//! `shape.course.stretches`). A walker anywhere on such a stretch sees whoever is anywhere else on it,
//! and what stands over its far end: the ground every line of sight between two points of its path
//! crosses is the view's, so the inside of its every bend, and some metres either side. It ends where
//! its stretch ends, rounded off: what lies between two views is as long as its own stretch, however wide
//! they are.
//!
//! The land is not cut for it. Zones ask how far they are from a view ([`crate::recipe::Zone::view`]), and
//! so does what grows ([`crate::recipe::Niche::view`]): a wood closes over the road where there is none
//! and stands back where there is one, whatever the road does in between.

use serde::{Deserialize, Serialize};

use crate::course::Line;
use crate::grid::{Frame, Grid};
use crate::num::{clamp01, max, min};
use crate::pace::Pace;
use crate::recipe::CourseSpec;

/// How far from a view's ends, metres, its ground begins to round off (less if it is narrower).
const ROUND: f32 = 10.0;
/// How far from a view its distance is still told, metres: beyond it is [`FAR`].
const TOLD: f32 = 60.0;
/// The distance of what is near no view.
pub const FAR: f32 = 1e9;

/// A stretch that is looked along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// Its stretch's place in [`Pace::laid`].
    pub stretch: u16,
    /// The hull of its path, its corners in order round it, and how far its ground goes on beyond that,
    /// metres: `beside` it across the map, and `on` past its ends, along z.
    pub hull: Vec<[f32; 2]>,
    pub beside: f32,
    pub on: f32,
    /// Where it ends, the lesser z first.
    pub ends: [f32; 2],
}

impl View {
    /// The views of `spec` along `path`, whose stretches lie as `pace` has them.
    pub(crate) fn along(spec: &CourseSpec, pace: &Pace, path: &Line, frame: Frame) -> Vec<View> {
        let edge = frame.bounds()[3];
        let mut views = Vec::new();
        for (k, laid) in pace.laid.iter().enumerate() {
            let Some(view) = laid.kind.and_then(|kind| spec.stretches[kind as usize].view.as_ref()) else { continue };
            let round = min(view.beside, ROUND);
            let ends = [edge - laid.to + view.short, edge - laid.from - view.short];
            let within = ends[0] + round..=ends[1] - round;
            let on = path.points.iter().filter(|p| within.contains(&p[1])).copied().collect();
            let hull = hull(on);
            if hull.len() > 1 {
                views.push(View { stretch: k as u16, hull, beside: view.beside, on: round, ends });
            }
        }
        views
    }

    /// How far out of the view's ground `(x, z)` is, metres, negative on it.
    pub fn out(&self, x: f32, z: f32) -> f32 {
        // Measured with z stretched by as much as it goes farther aside than on, so its ends are half
        // ellipses.
        let far = if self.on > 0.0 { self.beside / self.on } else { 1.0 };
        let (mut near, mut within) = ((f32::MAX, [0.0f32; 2]), self.hull.len() > 2);
        for (k, a) in self.hull.iter().enumerate() {
            let b = self.hull[(k + 1) % self.hull.len()];
            let (ux, uz, px, pz) = (b[0] - a[0], (b[1] - a[1]) * far, x - a[0], (z - a[1]) * far);
            within &= ux * pz - uz * px >= 0.0;
            let t = clamp01((px * ux + pz * uz) / max(ux * ux + uz * uz, 1e-6));
            let (dx, dz) = (px - t * ux, pz - t * uz);
            let off = dx * dx + dz * dz;
            if off < near.0 {
                near = (off, [dx, dz]);
            }
        }
        let off = near.0.sqrt();
        let out = (if within { -off } else { off }) - self.beside;
        if out <= 0.0 {
            // On it, whichever is nearer: its side, or its end.
            return max(out, max(self.ends[0] - z, z - self.ends[1]));
        }
        // Out of it, in metres again: by how fast that distance grows here.
        let [dx, dz] = near.1;
        out * off / max((dx * dx + dz * dz * far * far).sqrt(), 1e-6)
    }
}

/// Every sample's distance out of the nearest of `views`, metres, negative on its ground.
pub(crate) fn field(views: &[View], frame: Frame) -> Grid<f32> {
    let mut out = Grid::new(frame.nx, frame.nz, FAR);
    for view in views {
        let pad = view.beside + TOLD;
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &view.hull {
            for a in 0..2 {
                (lo[a], hi[a]) = (min(lo[a], p[a]), max(hi[a], p[a]));
            }
        }
        let (i0, j0) = frame.nearest(lo[0] - pad, lo[1] - pad);
        let (i1, j1) = frame.nearest(hi[0] + pad, hi[1] + pad);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let [x, z] = frame.position(i, j);
                let k = out.index(i, j);
                out.data[k] = min(out.data[k], view.out(x, z));
            }
        }
    }
    out
}

/// The corners of the convex hull of `points`, in order round it (each turn the same way).
fn hull(mut points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut round: Vec<[f32; 2]> = Vec::with_capacity(points.len() + 1);
    let mut half = |way: &mut dyn Iterator<Item = &[f32; 2]>| {
        let first = round.len();
        for p in way {
            while round.len() >= first + 2 {
                let ([ax, az], [bx, bz]) = (round[round.len() - 2], round[round.len() - 1]);
                if (bx - ax) * (p[1] - az) - (bz - az) * (p[0] - ax) > 0.0 {
                    break;
                }
                round.pop();
            }
            round.push(*p);
        }
        // Its last corner is the other half's first.
        round.pop();
    };
    half(&mut points.iter());
    half(&mut points.iter().rev());
    round
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hull_holds_every_line_between_two_of_its_points_and_no_more() {
        let bend: Vec<[f32; 2]> = (0..40).map(|k| k as f32 - 20.0).map(|z| [0.03 * z * z, z]).collect();
        let view = View { stretch: 0, hull: hull(bend.clone()), beside: 4.0, on: 4.0, ends: [-24.0, 23.0] };
        for a in bend.iter().step_by(3) {
            for b in bend.iter().step_by(3) {
                for t in [0.0, 0.3, 0.7, 1.0] {
                    let (x, z) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                    assert!(view.out(x, z) <= -4.0 + 1e-3, "{x} {z}: {}", view.out(x, z));
                }
            }
        }
        assert!((view.out(-9.0, 0.0) - 5.0).abs() < 1e-3, "{}", view.out(-9.0, 0.0));
        assert!(view.out(12.0, -30.0) > 5.0);
        let straight = View {
            stretch: 0,
            hull: hull(vec![[0.0, 0.0], [0.0, 5.0], [0.0, 10.0]]),
            beside: 2.0,
            on: 2.0,
            ends: [-2.0, 12.0],
        };
        assert!((straight.out(3.0, 5.0) - 1.0).abs() < 1e-4 && (straight.out(0.0, 13.0) - 1.0).abs() < 1e-4);
        // A wide view ends no farther on than a narrow one.
        let wide = View { stretch: 0, hull: straight.hull, beside: 40.0, on: 10.0, ends: [-10.0, 20.0] };
        assert!(wide.out(39.0, 5.0) < 0.0 && wide.out(41.0, 5.0) > 0.0);
        assert!((wide.out(0.0, 19.5) + 0.5).abs() < 1e-3 && (wide.out(38.0, 5.0) + 2.0).abs() < 1e-3);
        assert!((wide.out(0.0, 23.0) - 3.0).abs() < 1e-3);
        assert!(wide.out(30.0, 19.5) > 0.0, "its end is round");
    }
}
