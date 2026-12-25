//! **Strokes**: what a mark on the ground is drawn with. Every shape lying on the ground (a ring, a
//! sector, a strip, an arc, a line) is one brush stroke along its outline: a ribbon of the ground
//! it follows, its look ([`Look::Stroke`], [`Look::Dashes`]) painted by `guides.wgsl`. Nothing is
//! built, or drawn, inside it.
//!
//! **It lies on the ground, never on what stands on it.** The ground is asked every [`SPACING`]
//! metres along the stroke's middle. Where it leaps up and comes back down within [`BUMP`] metres
//! (a lantern's foot, a crate, a low wall crossed) something is standing there: the stroke goes on
//! under it at the ground's own height, and what stands there hides it. Where the ground leaps up
//! and stays up it is a step: the stroke climbs one a foot could ([`DRAPE_STEP`]) and breaks at a
//! higher one, as it does over a hole.
//!
//! **Its clock is a fuse.** A stroke with a clock (`progress`) is drawn whole from the start,
//! smouldering; it burns from where it is lit round both ways, and the moment its two ends meet is
//! the moment it is a clock for. A ring is lit where it is nearest the eye and closes on its far
//! side, a sector and a strip from their open end to the middle of the far one, a line from its
//! start to its end.

use integra_math::ease::smoothstep;

use super::*;

/// How far apart the ground is asked along a stroke, metres.
const SPACING: f32 = 0.3;
/// The fewest and the most sections a ring is drawn in, whatever its size.
const RING_SECTIONS: [f32; 2] = [64.0, 240.0];
/// A rise at least this high within a hand's width is something's edge, not a slope, metres.
const EDGE_RISE: f32 = 0.06;
/// The widest thing standing on the ground a stroke passes under rather than over, metres.
const BUMP: f32 = 3.5;
/// How far a drawn-out end tapers, metres, and how much of the stroke's weight is left at its tip.
const TAPER: [f32; 2] = [0.5, 0.35];
/// Of a stroke with no clock, or whose clock has run out: burnt all along.
const BURNT: f32 = 1000.0;

/// How a stroke is laid: how wide, metres (no wider than [`GuideMesh::rims_at_most`]); how far its
/// clock has run (0..1; 1: none, or run out); the length of a dash and the gap after it, metres
/// (0: solid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub width: f32,
    pub progress: f32,
    pub dash: f32,
}

impl Edge {
    /// Solid, `width` metres wide, with no clock.
    pub fn new(width: f32) -> Edge {
        Edge { width, progress: 1.0, dash: 0.0 }
    }

    /// Its clock, `progress` of the way run.
    pub fn progress(self, progress: f32) -> Edge {
        Edge { progress, ..self }
    }

    /// In dashes, each with the gap after it `metres` long.
    pub fn dashed(self, metres: f32) -> Edge {
        Edge { dash: metres, ..self }
    }
}

/// A path over the ground: where it goes (x, z), and how high the ground a stroke lies on is there
/// (NaN: none).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Course {
    points: Vec<[f32; 2]>,
    heights: Vec<f32>,
    closed: bool,
}

/// How a course is drawn along.
struct Drawn {
    /// Half its width, metres, and how far inside the course its middle runs.
    half: f32,
    inset: f32,
    /// How far its clock has run, 0..1 (1: burnt all along).
    progress: f32,
    /// Where along it the fuse is lit, metres (a closed course's).
    lit: f32,
    /// The fuse burns from both ends of an open course to its middle, not from its start to its end.
    both: bool,
    /// The length of a dash and its gap, metres (0: solid), and how many of them run past a second.
    dash: f32,
    drift: f32,
    /// Its ends taper.
    tapers: bool,
    /// Metres it fades in over from its start.
    fade_in: f32,
}

impl Course {
    pub(super) fn restart(&mut self, closed: bool) {
        self.points.clear();
        self.heights.clear();
        self.closed = closed;
    }

    /// The circle `radius` round `centre`, once round from +z towards +x.
    pub(super) fn ring(&mut self, centre: [f32; 2], radius: f32) {
        self.restart(true);
        let [least, most] = RING_SECTIONS;
        let n = (std::f32::consts::TAU * radius / SPACING).ceil().clamp(least, most) as usize;
        self.points.extend((0..n).map(|i| {
            let (sin, cos) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            [centre[0] + radius * sin, centre[1] + radius * cos]
        }));
    }

    /// On to `to`, straight, from where the course is (or from there, if it has not begun).
    fn on_to(&mut self, to: [f32; 2]) {
        let Some(&from) = self.points.last() else {
            self.points.push(to);
            return;
        };
        let span = (to[0] - from[0]).hypot(to[1] - from[1]);
        if span < 1e-3 {
            return;
        }
        let n = (span / SPACING).ceil().max(1.0) as usize;
        self.points.extend((1..=n).map(|i| {
            let t = i as f32 / n as f32;
            [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]
        }));
    }

    /// On along the circle `radius` round `centre`, from the heading `from` to `to` (radians from
    /// +z towards +x).
    fn round(&mut self, centre: [f32; 2], radius: f32, from: f32, to: f32) {
        let turn = to - from;
        let n = (turn.abs() * radius / SPACING).ceil().max((turn.abs() / 0.2).ceil()).max(1.0) as usize;
        for i in 0..=n {
            let (sin, cos) = (from + turn * i as f32 / n as f32).sin_cos();
            let p = [centre[0] + radius * sin, centre[1] + radius * cos];
            if self.points.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-3) {
                self.points.push(p);
            }
        }
    }

    /// Lay it on `ground` (see the module docs).
    pub(super) fn lay(&mut self, ground: Ground) {
        let Course { points, heights, closed } = self;
        heights.clear();
        heights.extend(points.iter().map(|&[x, z]| ground(x, z).unwrap_or(f32::NAN)));
        let n = points.len();
        if n < 2 {
            return;
        }
        // Round a closed course from its lowest point: never from the middle of a thing it passes.
        let start = if *closed {
            (0..n).filter(|&i| heights[i].is_finite()).min_by(|&a, &b| heights[a].total_cmp(&heights[b])).unwrap_or(0)
        } else {
            0
        };
        let at = |k: usize| (start + k) % n;
        let last = if *closed { n } else { n - 1 };
        let mut k = 0;
        while k < last {
            let (i, j) = (at(k), at(k + 1));
            let rise = heights[j] - heights[i];
            if rise > EDGE_RISE && sudden(points[i], points[j], [heights[i], heights[j]], ground) {
                // The way the ground was going before the leap.
                let before = (k >= 2).then(|| (heights[i] - heights[at(k - 2)]) / span(points[at(k - 2)], points[i]));
                let trend = before.filter(|t| t.abs() < 0.6).unwrap_or(0.0);
                let mut gone = 0.0;
                let mut back = None;
                for m in k + 1..last {
                    gone += span(points[at(m - 1)], points[at(m)]);
                    if gone > BUMP {
                        break;
                    }
                    let over = heights[at(m)] - (heights[i] + trend * gone);
                    if m > k + 1 && over < 0.5 * rise && over > -0.5 * rise - EDGE_RISE {
                        back = Some(m);
                        break;
                    }
                }
                // A closed course ends where it began, on the ground.
                if back.is_none() && *closed && last - k > 1 {
                    let rest: f32 = (k..last).map(|m| span(points[at(m)], points[at(m + 1)])).sum();
                    back = (rest <= BUMP).then_some(last);
                }
                if let Some(m) = back {
                    let (from, to) = (heights[i], heights[at(m)]);
                    for q in k + 1..m {
                        heights[at(q)] = from + (to - from) * (q - k) as f32 / (m - k) as f32;
                    }
                    k = m;
                    continue;
                }
            }
            k += 1;
        }
    }

    fn length(&self) -> f32 {
        let open: f32 = self.points.windows(2).map(|w| span(w[0], w[1])).sum();
        match (self.closed, self.points.first(), self.points.last()) {
            (true, Some(&a), Some(&b)) => open + span(b, a),
            _ => open,
        }
    }
}

fn span(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// Whether the ground rises from `a` to `b` (at `heights`) at an edge, not along a slope: most of the
/// rise within a quarter of the way.
fn sudden(mut a: [f32; 2], mut b: [f32; 2], heights: [f32; 2], ground: Ground) -> bool {
    let [mut lo, mut hi] = heights;
    let rise = hi - lo;
    for _ in 0..2 {
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let Some(h) = ground(mid[0], mid[1]) else { return true };
        if h - lo > hi - h {
            (b, hi) = (mid, h);
        } else {
            (a, lo) = (mid, h);
        }
    }
    hi - lo > 0.6 * rise
}

impl GuideMesh {
    /// A stroke's width: no wider than [`GuideMesh::rims_at_most`].
    fn half(&self, width: f32) -> f32 {
        0.5 * width.min(self.rim_most)
    }

    /// `draw` with the mesh's own course to lay (its room kept from shape to shape).
    fn laid(&mut self, draw: impl FnOnce(&mut GuideMesh, &mut Course)) {
        let mut course = std::mem::take(&mut self.course);
        self.placed(|mesh| draw(mesh, &mut course));
        self.course = course;
    }

    /// A ring of `radius` round `centre`: `edge`'s stroke, its outer side on the circle.
    pub(super) fn ring(&mut self, centre: [f32; 3], radius: f32, ground: Ground, edge: Edge, tint: &Tint) {
        self.laid(|mesh, course| {
            course.ring([centre[0], centre[2]], radius);
            course.lay(ground);
            mesh.ring_along(course, [centre[0], centre[2]], edge, tint);
        });
    }

    /// A ring laid before round `centre`.
    pub(super) fn ring_along(&mut self, course: &Course, centre: [f32; 2], edge: Edge, tint: &Tint) {
        // Lit where it is nearest the eye: its far side, which the eye sees whatever stands in it, is
        // where it closes.
        let near = (self.eye[0] - centre[0]).atan2(self.eye[2] - centre[1]).rem_euclid(std::f32::consts::TAU);
        let length = course.length();
        let half = self.half(edge.width).min(0.25 * length / std::f32::consts::TAU);
        let drawn = Drawn {
            half,
            inset: half,
            progress: edge.progress,
            lit: near / std::f32::consts::TAU * length,
            both: true,
            dash: if edge.dash > 0.0 { length / (length / edge.dash).round().max(3.0) } else { 0.0 },
            drift: if edge.dash > 0.0 { 0.06 } else { 0.0 },
            tapers: false,
            fade_in: 0.0,
        };
        self.stroke(course, &drawn, tint);
    }

    /// A sector of `radius` round `centre` (its `x` and `z`) facing `forward` (flat), `degrees`
    /// either side of it, lying on `ground`: one stroke out along one side, round its arc and back
    /// along the other, open where its striker stands. All the way round, a ring.
    #[allow(clippy::too_many_arguments)]
    pub fn sector(
        &mut self,
        centre: [f32; 3],
        forward: [f32; 3],
        radius: f32,
        degrees: f32,
        ground: Ground,
        edge: Edge,
        tint: &Tint,
    ) {
        if degrees >= 175.0 {
            self.ring(centre, radius, ground, edge, tint);
            return;
        }
        let Some(yaw) = heading(forward) else { return };
        if radius <= 0.0 {
            return;
        }
        let (half, spread) = (self.half(edge.width), degrees.max(1.0).to_radians());
        let middle = [centre[0], centre[2]];
        // The sides stand off the striker's feet: they begin a stride out.
        let from = (0.22 * radius).min(0.9);
        self.laid(|mesh, course| {
            course.restart(false);
            for (side, r) in [(-1.0, from), (-1.0, radius)] {
                course.on_to(polar(middle, r, yaw + side * spread));
            }
            course.round(middle, radius, yaw - spread, yaw + spread);
            course.on_to(polar(middle, from, yaw + spread));
            course.lay(ground);
            mesh.stroke(course, &Drawn::of(half, &edge, true), tint);
        });
    }

    /// Part of a circle of `radius` round `centre`, `degrees` either side of `forward`, lying on
    /// `ground`: one stroke, tapering at both ends.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(
        &mut self,
        centre: [f32; 3],
        forward: [f32; 3],
        radius: f32,
        degrees: f32,
        ground: Ground,
        edge: Edge,
        tint: &Tint,
    ) {
        let Some(yaw) = heading(forward) else { return };
        if radius <= 0.0 {
            return;
        }
        let (half, spread) = (self.half(edge.width), degrees.to_radians());
        self.laid(|mesh, course| {
            course.restart(false);
            course.round([centre[0], centre[2]], radius, yaw - spread, yaw + spread);
            course.lay(ground);
            mesh.stroke(course, &Drawn::of(half, &edge, true), tint);
        });
    }

    /// A strip along `path` (its `x` and `z`; at least two points), `width` metres wide, lying on
    /// `ground`: one stroke out along one side, round its far end and back along the other, open at
    /// its start (where what will run along it stands).
    pub fn strip(&mut self, path: &[[f32; 3]], width: f32, ground: Ground, edge: Edge, tint: &Tint) {
        let half = self.half(edge.width);
        let out = 0.5 * width;
        let Some(&end) = path.last().filter(|_| out > 0.0) else { return };
        let Some(arriving) = path.iter().rev().find_map(|p| heading(sub(end, *p))) else { return };
        self.laid(|mesh, course| {
            course.restart(false);
            let beside = |i: usize, side: f32| {
                let (a, b) = (path[i.saturating_sub(1)], path[(i + 1).min(path.len() - 1)]);
                let yaw = heading(sub(b, a)).unwrap_or(arriving);
                polar([path[i][0], path[i][2]], out, yaw + side * std::f32::consts::FRAC_PI_2)
            };
            for i in 0..path.len() {
                course.on_to(beside(i, -1.0));
            }
            let quarter = std::f32::consts::FRAC_PI_2;
            course.round([end[0], end[2]], out, arriving - quarter, arriving + quarter);
            for i in (0..path.len()).rev() {
                course.on_to(beside(i, 1.0));
            }
            course.lay(ground);
            mesh.stroke(course, &Drawn::of(half, &edge, true), tint);
        });
    }

    /// A line along `path` (its `x` and `z`), lying on `ground`: one stroke, its clock run from its
    /// start to its end.
    pub fn line(&mut self, path: &[[f32; 3]], ground: Ground, edge: Edge, tint: &Tint) {
        let half = self.half(edge.width);
        self.laid(|mesh, course| {
            course.along(path, 0.0);
            course.lay(ground);
            mesh.stroke(course, &Drawn::of(half, &edge, false), tint);
        });
    }

    /// A way over the ground under `path` (only `x` and `z` of each point count), `width` metres
    /// wide, lying on `ground`: a narrow one a single stroke, a wide one a stroke down each side,
    /// broken into the dashes `flow` moves along it.
    pub fn track(&mut self, path: &[[f32; 3]], width: f32, ground: Ground, flow: Flow, tint: &Tint) {
        let narrow = width <= TRACK_NARROW;
        let half = self.half(if narrow { width } else { TRACK_SIDE });
        let sides: &[f32] = if narrow { &[0.0] } else { &[-1.0, 1.0] };
        self.laid(|mesh, course| {
            for side in sides {
                course.along(path, side * (0.5 * width - half));
                course.lay(ground);
                let dash = if flow.spacing > 0.0 { flow.spacing } else { 0.0 };
                let drawn = Drawn {
                    half,
                    inset: 0.0,
                    progress: 1.0,
                    lit: 0.0,
                    both: false,
                    dash,
                    drift: if dash > 0.0 { flow.speed / dash } else { 0.0 },
                    tapers: true,
                    fade_in: flow.fade_in,
                };
                mesh.stroke(course, &drawn, tint);
            }
        });
    }

    /// Lay `drawn`'s stroke along `course`: two vertices a section, its inner side and its outer
    /// (`coord.y` -1 and 1; the inside of what it goes round clockwise, seen from above).
    fn stroke(&mut self, course: &Course, drawn: &Drawn, tint: &Tint) {
        let Course { points, heights, closed } = course;
        let n = points.len();
        if n < 2 || drawn.half <= 0.0 {
            return;
        }
        let length = course.length();
        let dashed = drawn.dash > 0.0;
        let look = if dashed { Look::Dashes } else { Look::Stroke };
        let sections = if *closed { n + 1 } else { n };
        let mut along = 0.0;
        let mut previous: Option<(u32, f32)> = None;
        for k in 0..sections {
            let i = k % n;
            let step = if k > 0 { span(points[(k - 1) % n], points[i]) } else { 0.0 };
            along += step;
            let height = heights[i];
            if !height.is_finite() {
                previous = None;
                continue;
            }
            // How far the fire has passed this point, metres (less than 0: still to come).
            let burn = if drawn.progress >= 1.0 {
                BURNT
            } else {
                let (from, whole) = if *closed {
                    let round = (along - drawn.lit).rem_euclid(length);
                    (round.min(length - round), 0.5 * length)
                } else if drawn.both {
                    (along.min(length - along), 0.5 * length)
                } else {
                    (along, length)
                };
                drawn.progress.max(0.0) * whole - from
            };
            let taper = if drawn.tapers {
                let [over, least] = TAPER;
                least + (1.0 - least) * smoothstep(0.0, over.min(0.3 * length), along.min(length - along))
            } else {
                1.0
            };
            let shown = if drawn.fade_in > 0.0 { smoothstep(0.0, drawn.fade_in, along) } else { 1.0 };
            let out = beside(points, *closed, i);
            let side = scale(out, drawn.half);
            let at = sub([points[i][0], height + DRAPE_LIFT, points[i][1]], scale(out, drawn.inset));
            let first = self.vertices.len() as u32;
            let mut color = tint.rgba();
            color[3] *= shown;
            // Round a closed one, both ways from where it begins: its bristles meet there.
            let coord = if dashed {
                along / drawn.dash
            } else if *closed {
                along.min(length - along)
            } else {
                along
            };
            for (sign, position) in [(-1.0, sub(at, side)), (1.0, add(at, side))] {
                self.vertices.push(GuideVertex {
                    position,
                    look: look as u32 as f32,
                    coord: [coord, sign],
                    params: [drawn.half, burn, taper, drawn.drift],
                    color,
                    through: 0.0,
                    draped: 1.0,
                    stark: tint.starkness.clamp(0.0, 1.0),
                });
            }
            if let Some((p, h)) = previous
                && !stepped(&[h, height], step)
            {
                self.quad(p, p + 1, first + 1, first);
            }
            previous = Some((first, height));
        }
    }
}

/// Which way is out beside a course's point `i`, as far as its corner there needs (a sharper one's
/// stroke is cut off rather than run out to a spike).
fn beside(points: &[[f32; 2]], closed: bool, i: usize) -> [f32; 3] {
    let n = points.len();
    let to = |a: usize, b: usize| {
        let (a, b) = (points[a], points[b]);
        normalize_or_zero([b[0] - a[0], 0.0, b[1] - a[1]])
    };
    let into = if i > 0 {
        to(i - 1, i)
    } else if closed {
        to(n - 1, 0)
    } else {
        to(0, 1)
    };
    let on = if i + 1 < n {
        to(i, i + 1)
    } else if closed {
        to(n - 1, 0)
    } else {
        to(n - 2, n - 1)
    };
    let tangent = normalize_or_zero(add(into, on));
    let reach = 1.0 / dot(tangent, on).max(0.6);
    [-tangent[2] * reach, 0.0, tangent[0] * reach]
}

/// The widest a track is drawn as a single stroke, and how wide a wider one's sides are, metres.
const TRACK_NARROW: f32 = 0.45;
const TRACK_SIDE: f32 = 0.1;

impl Drawn {
    /// An open course drawn as `edge` says, its ends tapering, its clock from `both` ends or one.
    fn of(half: f32, edge: &Edge, both: bool) -> Drawn {
        Drawn {
            half,
            inset: if both { half } else { 0.0 },
            progress: edge.progress,
            lit: 0.0,
            both,
            dash: edge.dash,
            drift: 0.0,
            tapers: true,
            fade_in: 0.0,
        }
    }
}

impl Course {
    /// Along `path`, `out` metres to its right.
    fn along(&mut self, path: &[[f32; 3]], out: f32) {
        self.restart(false);
        for (i, p) in path.iter().enumerate() {
            let (a, b) = (path[i.saturating_sub(1)], path[(i + 1).min(path.len() - 1)]);
            let t = normalize_or_zero([b[0] - a[0], 0.0, b[2] - a[2]]);
            self.on_to([p[0] - t[2] * out, p[2] + t[0] * out]);
        }
    }
}

/// The point `r` metres from `centre` at `yaw` (radians from +z towards +x).
fn polar(centre: [f32; 2], r: f32, yaw: f32) -> [f32; 2] {
    [centre[0] + r * yaw.sin(), centre[1] + r * yaw.cos()]
}

/// Which way `v` points over the ground, radians from +z towards +x (none: straight up, or nowhere).
fn heading(v: [f32; 3]) -> Option<f32> {
    (v[0].hypot(v[2]) > 1e-4).then(|| v[0].atan2(v[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EYE: [f32; 3] = [0.0, 3.0, -10.0];

    fn tint() -> Tint {
        Tint::new([0.5, 0.0, 0.05], 1.5, 1.0).stark()
    }

    /// The heights a ring of 4 m lies at over `ground`, above where it is built (none missing: its
    /// sections with ground under them), and how many sections it is drawn across.
    fn ring_over(ground: Ground) -> (Vec<f32>, usize) {
        let mut mesh = GuideMesh::new(EYE);
        mesh.disc([0.0; 3], 4.0, ground, Ring::new(0.04, 0.0), &tint());
        (mesh.vertices.iter().step_by(2).map(|v| v.position[1] - DRAPE_LIFT).collect(), mesh.indices.len() / 6)
    }

    #[test]
    fn a_ring_passes_under_what_stands_on_the_ground_and_never_climbs_it() {
        let (_, whole) = ring_over(&|_, _| Some(0.0));
        // A lantern on a stepped plinth where the ring runs, 0.9 m high, on level ground and on a
        // slope.
        let plinth = |x: f32, z: f32| {
            let off = (x - 4.0).abs().max(z.abs());
            if off < 0.4 {
                0.9
            } else if off < 0.7 {
                0.35
            } else {
                0.0
            }
        };
        for slope in [0.0, 0.25] {
            let land = move |x: f32, _: f32| slope * x;
            let (heights, drawn) = ring_over(&move |x, z| Some(land(x, z) + plinth(x, z)));
            assert_eq!(drawn, whole, "whole, slope {slope}");
            let top = heights.iter().fold(f32::MIN, |a, &h| a.max(h));
            assert!(top <= 4.0 * slope + 0.16, "slope {slope}: it climbs to {top}");
        }
    }

    #[test]
    fn a_ring_goes_up_a_step_and_breaks_at_a_wall_and_over_a_hole() {
        let (_, whole) = ring_over(&|_, _| Some(0.0));
        let (heights, drawn) = ring_over(&|x, _| Some(if x > 0.0 { 0.2 } else { 0.0 }));
        assert_eq!(drawn, whole, "a step");
        assert!(heights.contains(&0.2) && heights.contains(&0.0), "it follows it");
        let (_, drawn) = ring_over(&|x, _| Some(if x > 0.0 { 1.0 } else { 0.0 }));
        assert_eq!(drawn, whole - 2, "a wall");
        let (_, drawn) = ring_over(&|x, _| (x.abs() > 0.5).then_some(0.0));
        assert!(drawn < whole && drawn > whole * 8 / 10, "a crack across it");
    }

    #[test]
    fn a_ring_s_fuse_closes_on_its_far_side_as_its_clock_runs_out() {
        let flat = |_: f32, _: f32| Some(0.0);
        // The share of its sections burnt, and how far the farthest from the eye is from it.
        let burnt = |progress: f32| {
            let mut mesh = GuideMesh::new(EYE);
            mesh.disc([0.0; 3], 4.0, &flat, Ring::new(0.04, 0.0).progress(progress), &tint());
            let sections: Vec<&GuideVertex> = mesh.vertices.iter().step_by(2).collect();
            let passed = sections.iter().filter(|v| v.params[1] >= 0.0).count() as f32 / sections.len() as f32;
            let far = sections.iter().max_by(|a, b| a.position[2].total_cmp(&b.position[2])).unwrap().params[1];
            (passed, far)
        };
        for progress in [0.25, 0.5, 0.75] {
            let (passed, far) = burnt(progress);
            assert!((passed - progress).abs() < 0.03, "{progress}: {passed} burnt");
            assert!((far + (1.0 - progress) * 4.0 * std::f32::consts::PI).abs() < 0.3, "{progress}: {far} m to go");
        }
        let (passed, far) = burnt(0.99);
        assert!(passed > 0.95 && far < 0.0, "not before its time");
        assert_eq!(burnt(1.0).0, 1.0);
    }

    #[test]
    fn a_stroke_s_outer_side_is_outside_what_it_goes_round() {
        let flat = |_: f32, _: f32| Some(0.0);
        let ahead = [0.0, 0.0, 1.0];
        // Each with a point inside it.
        let shapes: [(&str, f32, &dyn Fn(&mut GuideMesh)); 4] = [
            ("disc", 3.0, &|m| m.disc([0.0, 0.0, 3.0], 2.0, &flat, Ring::new(0.05, 0.0), &tint())),
            ("sector", 3.0, &|m| m.sector([0.0; 3], ahead, 5.0, 40.0, &flat, Edge::new(0.1), &tint())),
            ("wide sector", 3.6, &|m| m.sector([0.0, 0.0, 3.0], ahead, 2.0, 120.0, &flat, Edge::new(0.1), &tint())),
            ("strip", 3.0, &|m| m.strip(&[[0.0; 3], [0.0, 0.0, 6.0]], 2.0, &flat, Edge::new(0.1), &tint())),
        ];
        for (name, z, draw) in shapes {
            let mut mesh = GuideMesh::new(EYE);
            draw(&mut mesh);
            for pair in mesh.vertices.chunks_exact(2) {
                let off = |v: &GuideVertex| v.position[0].hypot(v.position[2] - z);
                assert!(pair[0].coord[1] < 0.0 && off(&pair[1]) > off(&pair[0]) - 1e-3, "{name}: {pair:?}");
            }
        }
    }

    #[test]
    fn a_wide_track_is_its_two_sides_and_a_narrow_one_a_single_stroke() {
        let flat = |_: f32, _: f32| Some(0.0);
        let still = Flow { speed: 0.0, spacing: 0.0, fade_in: 0.0 };
        let across = |width: f32| {
            let mut mesh = GuideMesh::new(EYE);
            mesh.track(&[[0.0; 3], [0.0, 0.0, 5.0]], width, &flat, still, &tint());
            let x: Vec<f32> = mesh.vertices.iter().map(|v| v.position[0]).collect();
            (x.iter().fold(f32::MAX, |a, &b| a.min(b)), x.iter().fold(f32::MIN, |a, &b| a.max(b)), x)
        };
        let (left, right, _) = across(0.2);
        assert!((left + 0.1).abs() < 1e-4 && (right - 0.1).abs() < 1e-4);
        let (left, right, all) = across(3.0);
        assert!((left + 1.5).abs() < 1e-3 && (right - 1.5).abs() < 1e-3);
        assert!(all.iter().all(|x| x.abs() > 1.3), "nothing between them");
    }
}
